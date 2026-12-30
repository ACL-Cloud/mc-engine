use std::collections::{BTreeMap, BTreeSet};
use std::sync::{PoisonError, RwLock};
use std::time::{Duration, Instant};

use pumpkin_data::packet::CURRENT_MC_VERSION;
use pumpkin_util::version::JavaMinecraftVersion;

/// Thread-safe registry for Java Minecraft client versions supported by plugins.
#[derive(Debug)]
pub struct JavaVersions {
    versions: RwLock<BTreeMap<String, BTreeSet<JavaMinecraftVersion>>>,
    created: Instant,
}

/// How long after the start of the server a plugin may still announce its versions.
const ANNOUNCE_WINDOW: Duration = Duration::from_secs(60);
/// How long one client is held for that.
const ANNOUNCE_WAIT: Duration = Duration::from_secs(5);

impl Default for JavaVersions {
    fn default() -> Self {
        Self {
            versions: RwLock::default(),
            created: Instant::now(),
        }
    }
}

impl JavaVersions {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers the supported versions for a plugin.
    ///
    /// Any previous version registration for this plugin name is replaced.
    pub fn register(
        &self,
        plugin_name: &str,
        versions: impl IntoIterator<Item = JavaMinecraftVersion>,
    ) {
        self.register_if(plugin_name, versions, || true);
    }

    /// `register`, skipped once `open` returns false.
    pub(crate) fn register_if(
        &self,
        plugin_name: &str,
        versions: impl IntoIterator<Item = JavaMinecraftVersion>,
        open: impl FnOnce() -> bool,
    ) {
        let mut guard = self
            .versions
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        // Checked under the lock, so an unload sweep can't miss the insert
        if !open() {
            return;
        }
        let set = guard.entry(plugin_name.to_string()).or_default();
        set.clear();
        for version in versions {
            if version != JavaMinecraftVersion::Unknown {
                set.insert(version);
            }
        }
    }

    /// Unregisters all versions for a plugin (e.g. on plugin unload).
    pub fn unregister(&self, plugin_name: &str) {
        let mut guard = self
            .versions
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        guard.remove(plugin_name);
    }

    /// `admits_protocol`, for a client that logs in while the server is starting: the port opens
    /// before the plugins announce the versions they translate, and the player who woke the server
    /// is already there.
    pub async fn admits_protocol_soon(&self, protocol: u32) -> bool {
        let deadline = Instant::now() + ANNOUNCE_WAIT;
        while !self.admits_protocol(protocol) {
            if self.created.elapsed() > ANNOUNCE_WINDOW || Instant::now() > deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        true
    }

    /// Returns whether any plugin has explicitly registered this version.
    #[must_use]
    pub fn is_registered(&self, version: JavaMinecraftVersion) -> bool {
        if version == JavaMinecraftVersion::Unknown {
            return false;
        }
        let guard = self.versions.read().unwrap_or_else(PoisonError::into_inner);
        guard.values().any(|set| set.contains(&version))
    }

    /// Checks if a client version is admitted by either the server's current version
    /// or any loaded translation plugin.
    #[must_use]
    pub fn admits(&self, version: JavaMinecraftVersion) -> bool {
        if version == JavaMinecraftVersion::Unknown {
            return false;
        }
        if version == CURRENT_MC_VERSION {
            return true;
        }
        self.is_registered(version)
    }

    /// Checks if a client protocol number is admitted by either the server's current version
    /// or any loaded translation plugin.
    #[must_use]
    pub fn admits_protocol(&self, protocol: u32) -> bool {
        let version = JavaMinecraftVersion::from_protocol(protocol);
        if version != JavaMinecraftVersion::Unknown && self.admits(version) {
            return true;
        }

        let guard = self.versions.read().unwrap_or_else(PoisonError::into_inner);
        guard.values().any(|set| {
            set.iter().any(|v| {
                let p = v.protocol_version();
                p >= 0 && (p as u32) == protocol
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admits_current_mc_version() {
        let registry = JavaVersions::new();
        assert!(registry.admits(CURRENT_MC_VERSION));
        assert!(registry.admits_protocol(CURRENT_MC_VERSION.protocol_version() as u32));
    }

    #[tokio::test]
    async fn a_login_waits_for_a_plugin_that_announces_its_versions() {
        let registry = std::sync::Arc::new(JavaVersions::new());
        let old = JavaMinecraftVersion::V_1_8.protocol_version() as u32;
        let announcing = registry.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(120)).await;
            announcing.register("multiversion", vec![JavaMinecraftVersion::V_1_8]);
        });
        assert!(!registry.admits_protocol(old));
        assert!(registry.admits_protocol_soon(old).await);

        let started = Instant::now();
        let long_running = JavaVersions {
            created: started.checked_sub(ANNOUNCE_WINDOW * 2).unwrap(),
            ..JavaVersions::new()
        };
        assert!(!long_running.admits_protocol_soon(old).await);
        assert!(started.elapsed() < ANNOUNCE_WAIT, "refused at once");
    }

    #[test]
    fn admits_registered_version() {
        let registry = JavaVersions::new();
        assert!(!registry.admits(JavaMinecraftVersion::V_1_20_2));
        assert!(
            !registry.admits_protocol(JavaMinecraftVersion::V_1_20_2.protocol_version() as u32)
        );

        registry.register(
            "multiversion",
            vec![JavaMinecraftVersion::V_1_20_2, JavaMinecraftVersion::V_1_8],
        );
        assert!(registry.admits(JavaMinecraftVersion::V_1_20_2));
        assert!(registry.admits(JavaMinecraftVersion::V_1_8));
        assert!(registry.admits_protocol(JavaMinecraftVersion::V_1_20_2.protocol_version() as u32));
        assert!(registry.admits_protocol(JavaMinecraftVersion::V_1_8.protocol_version() as u32));

        // Unknown is never admitted
        assert!(!registry.admits(JavaMinecraftVersion::Unknown));

        // Unregister plugin
        registry.unregister("multiversion");
        assert!(!registry.admits(JavaMinecraftVersion::V_1_20_2));
        assert!(!registry.admits(JavaMinecraftVersion::V_1_8));
        assert!(registry.admits(CURRENT_MC_VERSION));
    }

    #[test]
    fn register_replaces_previous_list() {
        let registry = JavaVersions::new();
        registry.register("test_plugin", vec![JavaMinecraftVersion::V_1_8]);
        assert!(registry.admits(JavaMinecraftVersion::V_1_8));

        registry.register("test_plugin", vec![JavaMinecraftVersion::V_1_20_2]);
        assert!(!registry.admits(JavaMinecraftVersion::V_1_8));
        assert!(registry.admits(JavaMinecraftVersion::V_1_20_2));
    }
}
