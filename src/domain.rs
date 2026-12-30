//! Small domain types that keep identifiers, run tokens and pod states from
//! being confused with ordinary strings. The API crate exchanges plain strings;
//! they are converted at that boundary.
use runpod_cockpit::runpod::Pod;
use std::{borrow::Borrow, fmt, sync::Arc};

/// Identity of one asynchronous run. A response is accepted only while it
/// carries the token of the run that is still current, so late results of a
/// cancelled or replaced run are dropped.
///
/// Every new token is distinct; clones of one token compare equal.
#[derive(Clone, Debug)]
pub(crate) struct RunToken(Arc<()>);

impl RunToken {
    pub(crate) fn new() -> Self {
        Self(Arc::new(()))
    }
}

impl Default for RunToken {
    fn default() -> Self {
        Self::new()
    }
}

impl PartialEq for RunToken {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for RunToken {}

macro_rules! id_type {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub(crate) struct $name(String);

        impl $name {
            pub(crate) fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }

        impl From<&String> for $name {
            fn from(value: &String) -> Self {
                Self(value.clone())
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }

        impl From<$name> for String {
            fn from(value: $name) -> Self {
                value.0
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }

        // Ordering and hashing are those of the wrapped string, so maps keyed
        // by this type can be queried with a `&str`.
        impl Borrow<str> for $name {
            fn borrow(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl PartialEq<str> for $name {
            fn eq(&self, other: &str) -> bool {
                self.0 == other
            }
        }

        impl PartialEq<&str> for $name {
            fn eq(&self, other: &&str) -> bool {
                self.0 == *other
            }
        }

        impl PartialEq<String> for $name {
            fn eq(&self, other: &String) -> bool {
                &self.0 == other
            }
        }

        impl PartialEq<$name> for String {
            fn eq(&self, other: &$name) -> bool {
                self == &other.0
            }
        }

        impl PartialEq<$name> for str {
            fn eq(&self, other: &$name) -> bool {
                self == other.0
            }
        }
    };
}

id_type!(
    /// Runpod user ID that owns a session and its saved preferences.
    AccountId
);
id_type!(
    /// ID of a pod as reported by the Runpod API.
    PodId
);
id_type!(
    /// ID of a network volume as reported by the Runpod API.
    VolumeId
);

/// Desired state of a pod as reported by the Runpod API.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PodStatus {
    Running,
    Starting,
    Provisioning,
    Restarting,
    Exited,
    Terminated,
    Error,
    /// A state this version does not know. It is never treated as running.
    Other,
}

impl PodStatus {
    pub(crate) fn parse(status: &str) -> Self {
        match status {
            "RUNNING" => Self::Running,
            "STARTING" => Self::Starting,
            "PROVISIONING" => Self::Provisioning,
            "RESTARTING" => Self::Restarting,
            "EXITED" => Self::Exited,
            "TERMINATED" => Self::Terminated,
            "ERROR" => Self::Error,
            _ => Self::Other,
        }
    }

    pub(crate) fn of(pod: &Pod) -> Self {
        Self::parse(&pod.status)
    }

    /// The pod holds or is acquiring a machine.
    pub(crate) fn is_active(self) -> bool {
        matches!(
            self,
            Self::Running | Self::Starting | Self::Provisioning | Self::Restarting
        )
    }

    /// The pod is still coming up.
    pub(crate) fn is_starting(self) -> bool {
        matches!(self, Self::Starting | Self::Provisioning)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn run_tokens_match_only_their_own_clones() {
        let token = RunToken::new();
        assert_eq!(token, token.clone());
        assert_ne!(token, RunToken::new());
    }

    #[test]
    fn ids_compare_with_api_strings_and_key_maps_by_str() {
        let id = PodId::from("pod-1");
        assert_eq!(id, "pod-1");
        assert_eq!(String::from("pod-1"), id);
        assert_eq!(id.to_string(), "pod-1");
        let jobs = BTreeMap::from([(id, 7)]);
        assert_eq!(jobs.get("pod-1"), Some(&7));
        assert_eq!(jobs.get("pod-2"), None);
    }

    #[test]
    fn unknown_pod_states_are_neither_active_nor_starting() {
        assert!(PodStatus::parse("RESTARTING").is_active());
        assert!(PodStatus::parse("PROVISIONING").is_starting());
        assert!(!PodStatus::parse("RUNNING").is_starting());
        for status in ["EXITED", "TERMINATED", "ERROR", "PAUSED", "running", ""] {
            assert!(!PodStatus::parse(status).is_active(), "{status}");
        }
        assert_eq!(PodStatus::parse("PAUSED"), PodStatus::Other);
    }
}
