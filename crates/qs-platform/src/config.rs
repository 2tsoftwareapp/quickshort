//! Shared access to the Quickshort settings file across processes.

use serde::{de::DeserializeOwned, Serialize};
use std::{
    fs::{self, OpenOptions},
    io,
    path::{Path, PathBuf},
};
use toml_edit::DocumentMut;

/// Current config schema version. Version 0 = every config written before
/// versioning existed (no `schema_version` key). Bump when a migration is
/// added to [`migrate`].
pub const SCHEMA_VERSION: u32 = 1;

pub fn path() -> PathBuf {
    dirs::config_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("quickshort")
        .join("config.toml")
}

pub fn read<T: DeserializeOwned>(path: &Path) -> io::Result<T> {
    toml_edit::de::from_str(&fs::read_to_string(path)?).map_err(io::Error::other)
}

/// Merge the supplied fields into the latest file, preserving other owners' keys.
pub fn update(path: &Path, fields: &impl Serialize) -> io::Result<()> {
    let fields = document(fields)?;
    edit(path, |config| {
        for (key, value) in fields.iter() {
            config[key] = value.clone();
        }
    })
}

/// Write only the fields changed by an event, even if the caller's snapshot
/// predates a write from another process.
pub fn save_changes<T: Serialize>(path: &Path, before: &T, after: &T) -> io::Result<()> {
    let before = document(before)?;
    let after = document(after)?;
    edit(path, |config| {
        for (key, value) in after.iter() {
            if before
                .get(key)
                .is_none_or(|old| old.to_string() != value.to_string())
            {
                config[key] = value.clone();
            }
        }
        for (key, _) in before.iter() {
            if !after.contains_key(key) {
                config.remove(key);
            }
        }
    })
}

fn document(value: &impl Serialize) -> io::Result<DocumentMut> {
    toml_edit::ser::to_document(value).map_err(io::Error::other)
}

fn edit(path: &Path, update: impl FnOnce(&mut DocumentMut)) -> io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    // Lock a sibling file because atomic replacement changes config.toml's inode.
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("toml.lock"))?;
    lock.lock()?;

    let existing = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let mut config = existing.parse::<DocumentMut>().map_err(io::Error::other)?;
    update(&mut config);
    let updated = config.to_string();
    if existing == updated {
        return Ok(());
    }

    let tmp = path.with_extension("toml.tmp");
    let result = fs::write(&tmp, updated).and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Migrate `path` to [`SCHEMA_VERSION`], backing up first.
///
/// Returns `Ok(Some(backup))` when a migration ran, `Ok(None)` when the
/// file was already current or does not exist yet. A malformed file is a
/// hard error — it is preserved byte-for-byte and **never** rewritten,
/// because overwriting it would destroy the user's settings along with
/// the typo. The error message carries the line/column from the TOML
/// parser so the user can fix the exact spot.
/// Stamp a config file with `key = generation` once, so a later change of
/// shipped defaults can tell old files from new ones. A file that predates
/// the stamp also gets `legacy` written out explicitly (only keys it does
/// not set), freezing the behaviour its owner has been living with; a
/// missing file is created holding just the stamp. A malformed file is
/// never touched.
pub fn stamp_defaults(
    path: &Path,
    key: &str,
    generation: i64,
    legacy: &[(&str, &str)],
) -> io::Result<()> {
    let text = match fs::read_to_string(path) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let mut doc = match &text {
        Some(t) => match t.parse::<DocumentMut>() {
            Ok(d) => d,
            Err(_) => return Ok(()),
        },
        None => DocumentMut::new(),
    };
    if doc.contains_key(key) {
        return Ok(());
    }
    if text.is_some() {
        for (k, v) in legacy {
            if !doc.contains_key(k) {
                doc[*k] = toml_edit::value(*v);
            }
        }
    }
    doc[key] = toml_edit::value(generation);
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(path, doc.to_string())
}

pub fn migrate(path: &Path) -> io::Result<Option<PathBuf>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut doc = text.parse::<DocumentMut>().map_err(|e| {
        io::Error::other(format!(
            "config.toml is not valid TOML — fix or delete it (nothing was overwritten): {e}"
        ))
    })?;
    let version = doc
        .get("schema_version")
        .and_then(|v| v.as_integer())
        .unwrap_or(0) as u32;
    if version > SCHEMA_VERSION {
        return Err(io::Error::other(format!(
            "config.toml schema_version {version} is newer than this build understands              ({SCHEMA_VERSION}) — upgrade quickshort instead of rewriting the file"
        )));
    }
    if version == SCHEMA_VERSION {
        return Ok(None);
    }

    // Back up before touching anything: `config.toml.bak.0` for a v0
    // legacy file. Never overwrite an earlier backup — the first backup
    // is the closest to what the user actually wrote.
    let backup = path.with_extension(format!("toml.bak.{version}"));
    if !backup.exists() {
        fs::copy(path, &backup)?;
    }

    // v0 → v1: versioning is the only change so far; future migrations
    // chain here (v1 → v2, …) before the stamp.
    doc["schema_version"] = toml_edit::value(SCHEMA_VERSION as i64);
    let updated = doc.to_string();
    let tmp = path.with_extension("toml.mig.tmp");
    fs::write(&tmp, updated).and_then(|()| fs::rename(&tmp, path))?;
    Ok(Some(backup))
}

/// Keys present in the file but absent from `known` (a serialized default
/// of the app's config struct). Read-only inspection — the caller decides
/// how to surface them.
///
/// The reference keys are enumerated through JSON, not TOML: TOML
/// serialization drops `None` fields entirely, so every optional setting
/// (`save_dir` and friends) would false-positive as an unknown key. JSON
/// keeps them as explicit nulls and the key survives.
pub fn unknown_keys(path: &Path, known: &impl Serialize) -> Vec<String> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(doc) = text.parse::<DocumentMut>() else {
        return Vec::new(); // malformed — the parse-error path covers this
    };
    let serde_json::Value::Object(known) = serde_json::to_value(known).unwrap_or_default() else {
        return Vec::new();
    };
    doc.iter()
        .filter(|(key, _)| *key != "schema_version")
        .filter(|(key, _)| !known.contains_key(*key))
        .map(|(key, _)| key.to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn unknown_keys_tolerates_none_valued_option_fields() {
        // Regression: TOML serialization drops None fields, so a config
        // struct with `save_dir: Option<PathBuf> = None` produced a
        // reference document *without* save_dir — and every user who had
        // it set got a bogus unknown-key warning at startup.
        #[derive(serde::Serialize)]
        struct Cfg {
            real_key: String,
            opt_key: Option<String>,
        }
        let dir = std::env::temp_dir().join(format!("qs-unk-keys-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        fs::write(&path, "real_key = \"x\"\nopt_key = \"y\"\nrecrod_fps = 15\n").unwrap();
        let unknown = unknown_keys(
            &path,
            &Cfg {
                real_key: "x".into(),
                opt_key: None,
            },
        );
        assert_eq!(unknown, vec!["recrod_fps".to_string()]);
    }

    #[test]
    fn stale_settings_writes_preserve_newer_theme_and_unowned_fields() {
        let dir = std::env::temp_dir().join(format!("qs-config-merge-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        fs::write(
            &path,
            "# user settings\ntheme = \"light\"\naccent = \"purple\"\n\n[[profiles]]\nname = \"Default\"\n",
        )
        .unwrap();

        let before = BTreeMap::from([("theme", "light"), ("accent", "purple")]);
        update(&path, &BTreeMap::from([("theme", "dark")])).unwrap();
        let changed = BTreeMap::from([("theme", "light"), ("accent", "green")]);
        save_changes(&path, &before, &changed).unwrap();

        let watermark = "Team \"QA\"\\lab\n";
        update(&path, &BTreeMap::from([("watermark_text", watermark)])).unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        let config: DocumentMut = raw.parse().unwrap();
        assert_eq!(config["theme"].as_str(), Some("dark"));
        assert_eq!(config["accent"].as_str(), Some("green"));
        assert_eq!(config["watermark_text"].as_str(), Some(watermark));
        assert_eq!(
            config["profiles"]
                .as_array_of_tables()
                .unwrap()
                .get(0)
                .unwrap()["name"]
                .as_str(),
            Some("Default")
        );
        assert!(raw.contains("# user settings"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn migrate_stamps_legacy_config_and_backs_up() {
        let dir = std::env::temp_dir().join(format!("qs-config-mig-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        fs::write(&path, "theme = \"dark\"\n").unwrap();

        let backup = migrate(&path).unwrap().expect("migration should run");
        assert_eq!(backup, path.with_extension("toml.bak.0"));
        // The backup holds the byte-identical pre-migration file.
        assert_eq!(fs::read_to_string(&backup).unwrap(), "theme = \"dark\"\n");
        // The migrated file is stamped and keeps every user key.
        let migrated = fs::read_to_string(&path).unwrap();
        assert!(migrated.contains("schema_version"), "{migrated}");
        assert!(migrated.contains("theme = \"dark\""), "{migrated}");
        // Second run is a no-op and does not overwrite the first backup.
        assert!(migrate(&path).unwrap().is_none());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn migrate_preserves_malformed_config_with_actionable_error() {
        let dir = std::env::temp_dir().join(format!("qs-config-migbad-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        let broken = "theme = [\n";
        fs::write(&path, broken).unwrap();

        let err = migrate(&path).unwrap_err().to_string();
        assert!(err.contains("not valid TOML"), "{err}");
        assert!(err.contains("nothing was overwritten"), "{err}");
        assert!(err.contains("line"), "error should locate the problem: {err}");
        assert_eq!(fs::read_to_string(&path).unwrap(), broken);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn migrate_refuses_newer_schema() {
        let dir = std::env::temp_dir().join(format!("qs-config-mignew-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        let future = "schema_version = 999\n";
        fs::write(&path, future).unwrap();
        assert!(migrate(&path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), future);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn update_leaves_invalid_config_in_place() {
        let dir = std::env::temp_dir().join(format!("qs-config-invalid-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        let invalid = "theme = [";
        fs::write(&path, invalid).unwrap();

        assert!(update(&path, &BTreeMap::from([("theme", "dark")])).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), invalid);
        fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod stamp_tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("qs-stamp-{}-{name}.toml", std::process::id()))
    }

    #[test]
    fn old_file_keeps_legacy_values_and_never_overrides_set_keys() {
        let p = tmp("old");
        fs::write(&p, "theme = \"dark\"\nhotkey = \"F5\"\n").unwrap();
        stamp_defaults(&p, "gen", 2, &[("hotkey", "A"), ("hotkey_full", "B")]).unwrap();
        let t = fs::read_to_string(&p).unwrap();
        assert!(t.contains("hotkey = \"F5\"") && t.contains("hotkey_full = \"B\"") && t.contains("gen = 2"), "{t}");
        let again = t.clone();
        stamp_defaults(&p, "gen", 3, &[("hotkey", "Z")]).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), again, "a stamped file is left alone");
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn fresh_install_is_stamped_without_legacy_keys_and_bad_files_are_untouched() {
        let p = tmp("new");
        let _ = fs::remove_file(&p);
        stamp_defaults(&p, "gen", 2, &[("hotkey", "A")]).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap().trim(), "gen = 2");
        let bad = tmp("bad");
        fs::write(&bad, "this = = broken").unwrap();
        stamp_defaults(&bad, "gen", 2, &[("hotkey", "A")]).unwrap();
        assert_eq!(fs::read_to_string(&bad).unwrap(), "this = = broken");
        let _ = fs::remove_file(&p);
        let _ = fs::remove_file(&bad);
    }
}
