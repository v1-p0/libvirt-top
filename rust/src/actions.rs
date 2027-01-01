// ABOUTME: The actions libvirt-top can run on a domain.
// ABOUTME: Each one is offered in the commands popup and confirmed first.

/// The balloon stats period libvirt-top sets, in seconds.
pub const STATS_PERIOD: i64 = 10;

/// One action libvirt-top can run on a domain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Set the balloon stats period, in seconds.
    SetStatsPeriod(i64),
    /// Start a domain that is not running.
    Start,
    /// Ask a domain to shut down.
    Shutdown,
    /// Reboot a domain.
    Reboot,
    /// Suspend a domain.
    Suspend,
    /// Resume a suspended domain.
    Resume,
}

impl Action {
    /// The name shown in the commands popup.
    pub fn name(&self) -> String {
        match self {
            Self::SetStatsPeriod(period) => format!("set stats period {period}s"),
            Self::Start => "start".to_string(),
            Self::Shutdown => "shutdown".to_string(),
            Self::Reboot => "reboot".to_string(),
            Self::Suspend => "suspend".to_string(),
            Self::Resume => "resume".to_string(),
        }
    }

    /// The question the confirmation popup asks.
    pub fn question(&self, domain: &str) -> String {
        match self {
            Self::SetStatsPeriod(period) => {
                format!("Set the balloon stats period of {domain} to {period} seconds?")
            }
            Self::Start => format!("Start {domain}?"),
            Self::Shutdown => format!("Shut down {domain}?"),
            Self::Reboot => format!("Reboot {domain}?"),
            Self::Suspend => format!("Suspend {domain}?"),
            Self::Resume => format!("Resume {domain}?"),
        }
    }
}

/// What a command of the commands popup does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Run {
    /// Open the screen or the console of the domain.
    Connect,
    /// Show the XML of the domain with all its numbers.
    Inspect,
    /// Change the domain, after a confirmation.
    Action(Action),
}

/// One line of the commands popup.
#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    /// The text shown in the popup.
    pub label: String,
    /// What it does.
    pub run: Run,
    /// Why the command cannot run.
    pub disabled: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_action_names_itself() {
        let action = Action::SetStatsPeriod(10);

        assert_eq!(action.name(), "set stats period 10s");
        assert_eq!(
            action.question("web-01"),
            "Set the balloon stats period of web-01 to 10 seconds?"
        );
    }
}
