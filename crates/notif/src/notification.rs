use crate::Priority;

/// An alert to send: a short title, a body and a priority.
// No Copy here: String owns heap memory, so a Notification is moved, or cloned explicitly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notification {
    /// Short summary, e.g. `"Disk sdb"`.
    pub title: String,
    /// Body of the alert.
    pub message: String,
    /// How urgent the alert is.
    pub priority: Priority,
}

impl Notification {
    /// Creates a notification with the default priority (`Info`).
    // `impl Into<String>` accepts both "literal" (&str) and an existing String,
    // so callers don't have to write `.to_string()` everywhere.
    pub fn new(title: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            message: message.into(),
            priority: Priority::default(),
        }
    }

    /// Returns the same notification with another priority (builder style).
    // Takes `self` by value (consumes it) and gives it back modified: no copy of the strings,
    // and it chains: `Notification::new(..).with_priority(..)`.
    pub fn with_priority(mut self, priority: Priority) -> Self {
        self.priority = priority;
        self
    }

    /// Text sent to the user. `hostname` is passed in by the caller: this function
    /// must not look it up itself, so that it stays pure and testable.
    // `&self`: only borrows the notification, the caller keeps ownership.
    pub fn render(&self, hostname: &str) -> String {
        format!(
            "{} [{}] {}\n\n{}",
            self.priority.marker(),
            hostname,
            self.title,
            self.message
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_uses_info_priority() {
        let n = Notification::new("Disk", "sdb is failing");
        assert_eq!(n.title, "Disk");
        assert_eq!(n.message, "sdb is failing");
        assert_eq!(n.priority, Priority::Info);
    }

    #[test]
    fn with_priority_changes_only_the_priority() {
        let n = Notification::new("Disk", "sdb is failing").with_priority(Priority::Critical);
        assert_eq!(n.priority, Priority::Critical);
        assert_eq!(n.title, "Disk");
        assert_eq!(n.message, "sdb is failing");
    }

    #[test]
    fn renders_warning_with_hostname() {
        let n =
            Notification::new("Disk sdb", "5 reallocated sectors").with_priority(Priority::Warning);
        assert_eq!(
            n.render("tower"),
            "⚠️ [tower] Disk sdb\n\n5 reallocated sectors"
        );
    }

    #[test]
    fn renders_info_by_default() {
        let n = Notification::new("Backup", "done");
        assert_eq!(n.render("pc"), "ℹ️ [pc] Backup\n\ndone");
    }
}
