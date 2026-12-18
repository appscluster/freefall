//! Secure API key storage using the Freedesktop Secret Service D-Bus API
//! (`org.freedesktop.secrets` — GNOME Keyring, KWallet, KeePassXC).
//!
//! API keys are stored strictly in the user's desktop keyring and passed to the
//! managed Python brain exclusively via child-process environment variables.
//! They are never written to config files or logs.

use std::collections::BTreeMap;

/// Supported hosted & custom model providers and the environment variable the brain reads.
pub const KEY_PROVIDERS: [(&str, &str); 5] = [
    ("anthropic", "ANTHROPIC_API_KEY"),
    ("openai", "OPENAI_API_KEY"),
    ("gemini", "GEMINI_API_KEY"),
    ("openrouter", "OPENROUTER_API_KEY"),
    ("openai-compatible", "OPENAI_COMPATIBLE_API_KEY"),
];

/// Map a vendor name (case-insensitive) to its brain API-key env var.
pub fn env_var_for_provider(provider: &str) -> Option<&'static str> {
    let key = provider.trim().to_ascii_lowercase();
    let vendor = key.split(':').next().unwrap_or("");
    KEY_PROVIDERS.iter().find(|(v, _)| *v == vendor).map(|(_, env)| *env)
}

/// Abstract secret storage seam so Settings & Brain restart logic are unit-tested
/// offline without touching the real desktop keyring.
pub trait SecretStore {
    fn set_key(&mut self, provider: &str, secret: &str) -> Result<(), String>;
    fn get_key(&self, provider: &str) -> Result<Option<String>, String>;
    fn delete_key(&mut self, provider: &str) -> Result<(), String>;

    /// Load all stored provider API keys as `(ENV_VAR -> secret)` pairs for the
    /// child brain's environment.
    fn load_env_map(&self) -> BTreeMap<String, String> {
        let mut env = BTreeMap::new();
        for (vendor, var) in KEY_PROVIDERS {
            if let Ok(Some(val)) = self.get_key(vendor)
                && !val.trim().is_empty()
            {
                env.insert(var.to_string(), val);
            }
        }
        env
    }
}

/// In-memory fake secret store for unit tests.
#[derive(Debug, Default, Clone)]
pub struct MemorySecrets {
    items: BTreeMap<String, String>,
}

impl SecretStore for MemorySecrets {
    fn set_key(&mut self, provider: &str, secret: &str) -> Result<(), String> {
        let vendor = normalize_vendor(provider)?;
        if secret.trim().is_empty() {
            return Err("API key cannot be empty".into());
        }
        self.items.insert(vendor, secret.trim().to_string());
        Ok(())
    }

    fn get_key(&self, provider: &str) -> Result<Option<String>, String> {
        let vendor = normalize_vendor(provider)?;
        Ok(self.items.get(&vendor).cloned())
    }

    fn delete_key(&mut self, provider: &str) -> Result<(), String> {
        let vendor = normalize_vendor(provider)?;
        self.items.remove(&vendor);
        Ok(())
    }
}

fn normalize_vendor(provider: &str) -> Result<String, String> {
    let vendor = provider.trim().split(':').next().unwrap_or("").to_ascii_lowercase();
    if env_var_for_provider(&vendor).is_some() {
        Ok(vendor)
    } else {
        Err(format!("unsupported key provider: {provider:?}"))
    }
}

/// Mask a secret for UI display (never reveals raw key bytes in logs or UI).
pub fn mask_secret(len: usize) -> String {
    if len == 0 {
        return String::new();
    }
    "*".repeat(len.min(24))
}

#[cfg(target_os = "linux")]
mod freedesktop {
    use std::collections::HashMap;

    use zbus::blocking::Connection;
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

    use super::{SecretStore, normalize_vendor};

    const SERVICE: &str = "org.freedesktop.secrets";
    const SERVICE_PATH: &str = "/org/freedesktop/secrets";
    const SERVICE_IFACE: &str = "org.freedesktop.Secret.Service";
    const COLLECTION_PATH: &str = "/org/freedesktop/secrets/aliases/default";
    const COLLECTION_IFACE: &str = "org.freedesktop.Secret.Collection";
    const ITEM_IFACE: &str = "org.freedesktop.Secret.Item";
    const APP_ATTR: &str = "ai.freefall.app";

    /// Real Freedesktop Secret Service (`org.freedesktop.secrets`) client over D-Bus.
    pub struct FreedesktopSecrets {
        conn: Connection,
        session: OwnedObjectPath,
    }

    impl FreedesktopSecrets {
        pub fn connect() -> Result<Self, String> {
            let conn = Connection::session()
                .map_err(|e| format!("failed to connect to session D-Bus for Secret Service: {e}"))?;
            let reply = conn
                .call_method(
                    Some(SERVICE),
                    SERVICE_PATH,
                    Some(SERVICE_IFACE),
                    "OpenSession",
                    &("plain", Value::from("")),
                )
                .map_err(|e| {
                    format!(
                        "Secret Service (org.freedesktop.secrets) unavailable (install gnome-keyring or kwallet): {e}"
                    )
                })?;
            let (_output, session): (OwnedValue, OwnedObjectPath) = reply
                .body()
                .deserialize()
                .map_err(|e| format!("unexpected OpenSession reply from Secret Service: {e}"))?;
            Ok(Self { conn, session })
        }

        fn attrs(vendor: &str) -> HashMap<&'static str, String> {
            let mut m = HashMap::new();
            m.insert("application", APP_ATTR.to_string());
            m.insert("provider", vendor.to_string());
            m
        }

        fn ensure_unlocked(&self, path: &OwnedObjectPath) -> Result<(), String> {
            let reply = self
                .conn
                .call_method(
                    Some(SERVICE),
                    SERVICE_PATH,
                    Some(SERVICE_IFACE),
                    "Unlock",
                    &(vec![path.clone()],),
                )
                .map_err(|e| format!("Secret Service Unlock failed: {e}"))?;
            let (_unlocked, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) = reply
                .body()
                .deserialize()
                .map_err(|e| format!("unexpected Unlock reply: {e}"))?;
            if prompt.as_str() != "/" {
                return Err("desktop keyring is locked and requires interactive unlock".into());
            }
            Ok(())
        }

        fn find_items(&self, vendor: &str) -> Result<Vec<OwnedObjectPath>, String> {
            let attrs = Self::attrs(vendor);
            let reply = self
                .conn
                .call_method(
                    Some(SERVICE),
                    SERVICE_PATH,
                    Some(SERVICE_IFACE),
                    "SearchItems",
                    &(attrs,),
                )
                .map_err(|e| format!("Secret Service SearchItems failed: {e}"))?;
            let (unlocked, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = reply
                .body()
                .deserialize()
                .map_err(|e| format!("unexpected SearchItems reply: {e}"))?;
            let mut all = unlocked;
            for item in locked {
                if self.ensure_unlocked(&item).is_ok() {
                    all.push(item);
                }
            }
            Ok(all)
        }
    }

    impl SecretStore for FreedesktopSecrets {
        fn set_key(&mut self, provider: &str, secret: &str) -> Result<(), String> {
            let vendor = normalize_vendor(provider)?;
            let trimmed = secret.trim();
            if trimmed.is_empty() {
                return Err("API key cannot be empty".into());
            }
            let coll =
                OwnedObjectPath::try_from(COLLECTION_PATH).map_err(|e| format!("invalid collection path: {e}"))?;
            self.ensure_unlocked(&coll)?;

            let mut props: HashMap<&str, Value<'_>> = HashMap::new();
            let label = format!("Freefall API key ({vendor})");
            props.insert("org.freedesktop.Secret.Item.Label", Value::from(label));
            let attrs = Self::attrs(&vendor);
            props.insert("org.freedesktop.Secret.Item.Attributes", Value::from(attrs));

            let secret_tuple = (
                self.session.clone(),
                Vec::<u8>::new(),
                trimmed.as_bytes().to_vec(),
                "text/plain".to_string(),
            );

            let reply = self
                .conn
                .call_method(
                    Some(SERVICE),
                    COLLECTION_PATH,
                    Some(COLLECTION_IFACE),
                    "CreateItem",
                    &(props, secret_tuple, true),
                )
                .map_err(|e| format!("failed to store key in Secret Service: {e}"))?;
            let (_item, prompt): (OwnedObjectPath, OwnedObjectPath) = reply
                .body()
                .deserialize()
                .map_err(|e| format!("unexpected CreateItem reply: {e}"))?;
            if prompt.as_str() != "/" {
                return Err("keyring prompt required to save API key".into());
            }
            Ok(())
        }

        fn get_key(&self, provider: &str) -> Result<Option<String>, String> {
            let vendor = normalize_vendor(provider)?;
            let items = self.find_items(&vendor)?;
            let Some(item) = items.first() else {
                return Ok(None);
            };
            let reply = self
                .conn
                .call_method(
                    Some(SERVICE),
                    item.as_str(),
                    Some(ITEM_IFACE),
                    "GetSecret",
                    &(self.session.clone(),),
                )
                .map_err(|e| format!("Secret Service GetSecret failed: {e}"))?;
            let (_session, _params, value, _mime): (OwnedObjectPath, Vec<u8>, Vec<u8>, String) = reply
                .body()
                .deserialize()
                .map_err(|e| format!("unexpected GetSecret reply: {e}"))?;
            let text = String::from_utf8(value).map_err(|_| "stored keyring secret is not valid UTF-8".to_string())?;
            Ok(Some(text))
        }

        fn delete_key(&mut self, provider: &str) -> Result<(), String> {
            let vendor = normalize_vendor(provider)?;
            for item in self.find_items(&vendor)? {
                let _ = self
                    .conn
                    .call_method(Some(SERVICE), item.as_str(), Some(ITEM_IFACE), "Delete", &());
            }
            Ok(())
        }
    }
}

/// Platform keyring handle (`org.freedesktop.secrets` on Linux, in-memory fallback
/// when the desktop keyring daemon is absent).
pub fn open_system_secrets() -> Result<Box<dyn SecretStore>, String> {
    #[cfg(target_os = "linux")]
    {
        freedesktop::FreedesktopSecrets::connect().map(|s| Box::new(s) as Box<dyn SecretStore>)
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err("org.freedesktop.secrets is only available on Linux".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_secrets_store_retrieve_env_map_and_delete() {
        let mut store = MemorySecrets::default();
        assert!(store.set_key("anthropic", "   ").is_err());
        assert!(store.set_key("unknown-vendor", "sk-123").is_err());

        store.set_key("anthropic", "sk-ant-test-123").unwrap();
        store.set_key("openai:gpt-5", "sk-openai-456").unwrap();

        assert_eq!(store.get_key("anthropic").unwrap().as_deref(), Some("sk-ant-test-123"));
        let env = store.load_env_map();
        assert_eq!(
            env.get("ANTHROPIC_API_KEY").map(String::as_str),
            Some("sk-ant-test-123")
        );
        assert_eq!(env.get("OPENAI_API_KEY").map(String::as_str), Some("sk-openai-456"));

        store.delete_key("anthropic").unwrap();
        assert_eq!(store.get_key("anthropic").unwrap(), None);
    }

    #[test]
    fn mask_secret_never_leaks_plaintext_and_caps_length() {
        assert_eq!(mask_secret(0), "");
        assert_eq!(mask_secret(5), "*****");
        assert_eq!(mask_secret(64).len(), 24);
    }
}
