use std::sync::{Mutex, MutexGuard, PoisonError};

use serde_json::{Value, json};

use ob_machine::pressure_state::PressureState;
use ob_machine::priority;

#[derive(Debug, Default)]
struct Parts {
    pressure: Option<PressureState>,
    priority: Option<priority::Report>,
    reap: Option<Value>,
    watch: Option<Value>,
}

#[derive(Debug, Default)]
pub struct MachineStore(Mutex<Parts>);

impl MachineStore {
    fn parts(&self) -> MutexGuard<'_, Parts> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn pressure(&self) -> Option<PressureState> {
        self.parts().pressure.clone()
    }

    pub(crate) fn keep_pressure(&self, state: PressureState) {
        self.parts().pressure = Some(state);
    }

    pub(crate) fn forget_pressure(&self) {
        self.parts().pressure = None;
    }

    pub(crate) fn keep_priority(&self, report: priority::Report) {
        self.parts().priority = Some(report);
    }

    pub(crate) fn keep_reap(&self, marks: Value) {
        self.parts().reap = Some(marks);
    }

    pub(crate) fn keep_watch(&self, status: Value) {
        self.parts().watch = Some(status);
    }

    #[must_use]
    pub fn view(&self) -> Value {
        let parts = self.parts();

        json!({
            "pressure": parts.pressure,
            "priority": parts.priority,
            "reap": parts.reap,
            "watch": parts.watch,
        })
    }
}
