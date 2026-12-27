//! 仅随会话、设备或用户操作事件尝试写入，失败时保留上次成功的端点。
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[derive(Clone)]
struct Failure {
    target: Option<String>,
    retry_at: Instant,
    delay: Duration,
}

#[derive(Clone)]
struct Binding {
    exe: String,
    endpoint: Option<String>,
    failure: Option<Failure>,
}

#[derive(Clone, Default)]
pub(crate) struct BindingCache(HashMap<u32, Binding>);

pub(crate) struct PolicyRequest {
    pub exe: String,
    pub pid: u32,
    pub target: Option<String>,
    pub restore_unknown: bool,
    pub virtual_target: bool,
}

impl BindingCache {
    pub fn endpoint(&self, pid: u32, exe: &str) -> Option<&String> {
        self.0
            .get(&pid)
            .filter(|b| b.exe.eq_ignore_ascii_case(exe))?
            .endpoint
            .as_ref()
    }

    /// 会话消失后仍可能需要释放已写入的偏好。只保留仍在运行且身份匹配的记录。
    pub fn retain_live(&mut self, mut is_live: impl FnMut(u32, &str) -> bool) {
        self.0.retain(|&pid, binding| is_live(pid, &binding.exe));
    }

    pub fn managed(&self) -> impl Iterator<Item = (u32, &str)> {
        self.0.iter().filter_map(|(&pid, b)| {
            (b.endpoint.is_some() || b.failure.is_some()).then_some((pid, b.exe.as_str()))
        })
    }

    /// 返回实际成功写入的标志，命中缓存、未到重试时刻均不计成功。
    pub fn apply(
        &mut self,
        request: &PolicyRequest,
        now: Instant,
        write: impl FnOnce() -> Result<(), String>,
    ) -> Result<bool, String> {
        let PolicyRequest {
            pid, exe, target, ..
        } = request;
        let prior = self.0.get(pid).filter(|b| &b.exe == exe);
        let failed = prior.and_then(|b| b.failure.as_ref());
        if failed.is_none() {
            if let Some(b) = prior {
                if b.endpoint == *target {
                    return Ok(false);
                }
            } else if target.is_none() && !request.restore_unknown {
                return Ok(false);
            }
        }
        let same_failure = failed.filter(|f| f.target == *target);
        if same_failure.is_some_and(|f| now < f.retry_at) {
            return Ok(false);
        }

        // 部分角色可能已写入，失败后即便切回先前的端点，也需要重新同步各角色。
        let mut binding = Binding {
            exe: exe.clone(),
            endpoint: prior.and_then(|b| b.endpoint.clone()),
            failure: None,
        };
        let result = write();
        if result.is_ok() {
            binding.endpoint.clone_from(target);
        } else {
            let delay = same_failure.map_or(Duration::from_secs(30), |f| {
                (f.delay * 2).min(Duration::from_secs(300))
            });
            binding.failure = Some(Failure {
                target: target.clone(),
                retry_at: now + delay,
                delay,
            });
        }
        self.0.insert(*pid, binding);
        result.map(|()| true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(target: Option<&str>) -> PolicyRequest {
        PolicyRequest {
            exe: "msedge.exe".into(),
            pid: 23720,
            target: target.map(String::from),
            restore_unknown: true,
            virtual_target: false,
        }
    }

    #[test]
    fn failed_startup_restore_is_not_success_or_retried_on_every_event() {
        let mut cache = BindingCache::default();
        let req = request(None);
        let now = Instant::now();
        let fail = || Err("0x80070057".to_owned());
        assert!(cache.apply(&req, now, fail).is_err());
        assert_eq!(cache.apply(&req, now, || unreachable!()), Ok(false));
        let retry = now + Duration::from_secs(30);
        assert!(cache.apply(&req, retry, fail).is_err());
        assert_eq!(
            cache.apply(&req, retry + Duration::from_secs(59), || unreachable!()),
            Ok(false)
        );
        assert_eq!(
            cache.apply(&req, retry + Duration::from_secs(60), || Ok(())),
            Ok(true)
        );
        assert_eq!(
            cache.apply(&req, retry + Duration::from_secs(61), || unreachable!()),
            Ok(false)
        );
    }

    #[test]
    fn failed_release_preserves_endpoint_and_target_changes_bypass_backoff() {
        let mut cache = BindingCache::default();
        let now = Instant::now();
        let route = request(Some("蓝牙耳机"));
        let mut release = request(None);
        release.restore_unknown = false;
        assert_eq!(cache.apply(&release, now, || unreachable!()), Ok(false));
        assert_eq!(cache.apply(&route, now, || Ok(())), Ok(true));
        assert!(cache.apply(&release, now, || Err("失败".into())).is_err());
        assert_eq!(cache.endpoint(route.pid, &route.exe), route.target.as_ref());
        assert_eq!(cache.apply(&route, now, || Ok(())), Ok(true));
        assert_eq!(cache.apply(&release, now, || Ok(())), Ok(true));
        assert!(cache.endpoint(route.pid, &route.exe).is_none());
    }

    #[test]
    fn failed_write_does_not_suppress_new_target_or_reused_pid() {
        let mut cache = BindingCache::default();
        let now = Instant::now();
        let mut route = request(Some("蓝牙耳机"));
        assert!(cache.apply(&route, now, || Err("失败".into())).is_err());
        assert_eq!(cache.apply(&route, now, || unreachable!()), Ok(false));
        route.target = Some("扬声器".into());
        assert_eq!(cache.apply(&route, now, || Ok(())), Ok(true));
        route.exe = "game.exe".into();
        assert!(cache.endpoint(route.pid, &route.exe).is_none());
        assert_eq!(cache.apply(&route, now, || Ok(())), Ok(true));
        cache.retain_live(|_, _| false);
        assert!(cache.managed().next().is_none());
    }
}
