use super::model::Action;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Busy {
    pub maintenance: bool,
    pub critical: bool,
    pub disconnecting: bool,
}
impl Busy {
    pub fn any(self) -> bool {
        self.maintenance || self.critical || self.disconnecting
    }
    pub fn can_disconnect(self) -> bool {
        !self.critical && !self.disconnecting
    }
}
impl From<bool> for Busy {
    fn from(value: bool) -> Self {
        Self {
            critical: value,
            ..Self::default()
        }
    }
}
#[derive(Default)]
pub struct Operations {
    next: u64,
    work: Option<(u64, bool)>,
    disconnect: Option<u64>,
    silence_through: u64,
}
impl Operations {
    pub fn busy(&self) -> Busy {
        Busy {
            maintenance: self.work.is_some_and(|(_, critical)| !critical),
            critical: self.work.is_some_and(|(_, critical)| critical),
            disconnecting: self.disconnect.is_some(),
        }
    }
    pub fn begin(&mut self, action: &Action) -> Option<u64> {
        let disconnect = matches!(action, Action::Disconnect);
        if if disconnect {
            !self.busy().can_disconnect()
        } else {
            self.busy().any()
        } {
            return None;
        }
        self.next += 1;
        if disconnect {
            self.disconnect = Some(self.next);
            self.silence_through = self.next - 1;
        } else {
            let critical = !matches!(
                action,
                Action::Verify
                    | Action::Refresh(_)
                    | Action::RecheckRegion(_)
                    | Action::RecheckNode(_)
            );
            self.work = Some((self.next, critical));
        }
        Some(self.next)
    }
    pub fn finish(&mut self, id: u64) -> bool {
        if self.work.is_some_and(|(current, _)| current == id) {
            self.work = None;
        }
        if self.disconnect == Some(id) {
            self.disconnect = None;
        }
        id > self.silence_through
    }
}
