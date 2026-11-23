//! Cancellable preparation/download jobs. Never wrap a configuration commit in run().
use crate::sync_util::MutexExt;
use anyhow::{Result, ensure};
use serde::Serialize;
use std::{future::Future, sync::Mutex};
use tokio::sync::watch;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub id: String,
    pub phase: String,
    pub received: u64,
    pub total: Option<u64>,
    pub running: bool,
}
struct Active {
    progress: Progress,
    cancel: watch::Sender<bool>,
}
#[derive(Default)]
pub struct Operation {
    active: Mutex<Option<Active>>,
}
impl Operation {
    pub fn status(&self) -> Option<Progress> {
        self.active
            .lock_recover()
            .as_ref()
            .map(|a| a.progress.clone())
    }
    pub fn progress(&self, phase: &str, received: u64, total: Option<u64>) {
        if let Some(a) = self
            .active
            .lock_recover()
            .as_mut()
            .filter(|a| a.progress.running)
        {
            a.progress.phase = phase.into();
            a.progress.received = received;
            a.progress.total = total;
        }
    }
    pub fn phase(&self, phase: &str) {
        self.progress(phase, 0, None);
    }
    pub fn cancel(&self, id: &str) -> bool {
        let active = self.active.lock_recover();
        if let Some(a) = active
            .as_ref()
            .filter(|a| a.progress.id == id && a.progress.running)
        {
            a.cancel.send_replace(true);
            true
        } else {
            false
        }
    }
    pub async fn run<T>(&self, id: String, work: impl Future<Output = Result<T>>) -> Result<T> {
        ensure!(uuid::Uuid::parse_str(&id).is_ok(), "操作标识无效");
        let (cancel, mut receiver) = watch::channel(false);
        {
            let mut active = self.active.lock_recover();
            ensure!(
                !active.as_ref().is_some_and(|a| a.progress.running),
                "已有任务正在进行"
            );
            *active = Some(Active {
                progress: Progress {
                    id,
                    phase: "准备中".into(),
                    received: 0,
                    total: None,
                    running: true,
                },
                cancel,
            });
        }
        struct Finish<'a>(&'a Operation);
        impl Drop for Finish<'_> {
            fn drop(&mut self) {
                if let Some(a) = self.0.active.lock_recover().as_mut() {
                    a.progress.running = false;
                }
            }
        }
        let _finish = Finish(self);
        tokio::select! {
            biased;
            _ = receiver.changed() => { self.phase("已取消"); anyhow::bail!("操作已取消，草稿已保留"); }
            result = work => { self.phase(if result.is_ok() { "已完成" } else { "失败" }); result }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn cancellation_drops_work_and_stale_id_cannot_cancel_successor() {
        let op = Operation::default();
        let id = uuid::Uuid::new_v4().to_string();
        let cancel = async {
            tokio::task::yield_now().await;
            assert!(!op.cancel("old"));
            assert!(op.cancel(&id));
        };
        let (result, _) = tokio::join!(
            op.run(id.clone(), std::future::pending::<Result<()>>()),
            cancel
        );
        assert!(result.unwrap_err().to_string().contains("取消"));
        let next = uuid::Uuid::new_v4().to_string();
        op.run(next, async {
            assert!(!op.cancel(&id));
            Ok(())
        })
        .await
        .unwrap();
        assert!(!op.status().unwrap().running);
    }
}
