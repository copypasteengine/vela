use super::model::Action;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Busy {
    pub critical: bool,
    pub disconnecting: bool,
}
impl Busy {
    pub fn any(self) -> bool {
        self.critical || self.disconnecting
    }
    pub fn can_disconnect(self) -> bool {
        !self.any()
    }
}
impl From<bool> for Busy {
    fn from(critical: bool) -> Self {
        Self {
            critical,
            ..Self::default()
        }
    }
}
#[derive(Default)]
pub struct Operations {
    next: u64,
    work: Option<(u64, bool)>,
}
impl Operations {
    pub fn busy(&self) -> Busy {
        Busy {
            critical: self.work.is_some_and(|(_, disconnect)| !disconnect),
            disconnecting: self.work.is_some_and(|(_, disconnect)| disconnect),
        }
    }
    pub fn begin(&mut self, action: &Action) -> Option<u64> {
        if self.work.is_some() && (!matches!(action, Action::CancelConnect) || self.busy().disconnecting) {
            return None;
        }
        self.next += 1;
        self.work = Some((self.next, matches!(action, Action::Disconnect | Action::CancelConnect)));
        Some(self.next)
    }
    pub fn finish(&mut self, id: u64) -> bool {
        if self.work.is_some_and(|(current, _)| current == id) {
            self.work = None;
            true
        } else {
            false
        }
    }
}
