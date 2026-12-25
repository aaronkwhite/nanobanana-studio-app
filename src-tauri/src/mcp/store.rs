//! What the server and the connector share in the data folder: the socket they talk over, the port for "another agent",
//! and one token file for each connected agent. The folder is open to this user only, which is what makes the socket
//! trustworthy: nobody else can put one there.

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join("agents")
}

fn token_file(data_dir: &Path, id: &str) -> PathBuf {
    dir(data_dir).join(format!("{id}.token"))
}

/// A token shown in the "another agent" preview. The server does not accept it until the person connects.
fn offered_file(data_dir: &Path, id: &str) -> PathBuf {
    dir(data_dir).join(format!("{id}.offered"))
}

/// macOS allows 104 bytes, the closing zero included.
const SOCKET_PATH_LIMIT: usize = 103;

pub fn socket(data_dir: &Path) -> PathBuf {
    dir(data_dir).join("app.sock")
}

pub fn socket_fits(data_dir: &Path) -> bool {
    socket(data_dir).as_os_str().len() <= SOCKET_PATH_LIMIT
}

/// Makes the folder, and closes it to everyone else if something opened it.
pub fn lock_down(data_dir: &Path) -> io::Result<()> {
    let dir = dir(data_dir);
    fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))
}

/// A folder nobody else can enter, but we can, is our own.
pub fn is_private(data_dir: &Path) -> bool {
    fs::symlink_metadata(dir(data_dir)).is_ok_and(|m| m.is_dir() && m.permissions().mode() & 0o077 == 0)
}

/// The guide as we last wrote it to this skill folder, so a copy the person edited is never touched.
fn skill_file(data_dir: &Path, folder: &str) -> PathBuf {
    dir(data_dir).join(format!("skill{}.md", folder.replace('/', "-")))
}

pub fn last_skill(data_dir: &Path, folder: &str) -> Option<String> {
    fs::read_to_string(skill_file(data_dir, folder)).ok()
}

pub fn save_last_skill(data_dir: &Path, folder: &str, text: &str) -> io::Result<()> {
    write_private(&skill_file(data_dir, folder), text)
}

/// Writes a file only this user can read, in one step, so nobody ever sees half of it.
fn write_private(path: &Path, text: &str) -> io::Result<()> {
    let parent = path.parent().expect("a file in the agents folder");
    fs::DirBuilder::new().recursive(true).mode(0o700).create(parent)?;
    let temp = parent.join(format!(".{}.tmp", uuid::Uuid::new_v4().simple()));
    let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temp)?;
    let done = f.write_all(text.as_bytes()).and_then(|()| f.sync_all()).and_then(|()| fs::rename(&temp, path));
    if done.is_err() {
        let _ = fs::remove_file(&temp);
    }
    done
}

fn read(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

/// 64 hex characters from the system's random source.
fn new_token() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

pub fn port(data_dir: &Path) -> Option<u16> {
    read(&dir(data_dir).join("port"))?.parse().ok()
}

pub fn save_port(data_dir: &Path, port: u16) -> io::Result<()> {
    write_private(&dir(data_dir).join("port"), &port.to_string())
}

pub fn token(data_dir: &Path, id: &str) -> Option<String> {
    read(&token_file(data_dir, id))
}

/// The token this agent already has, or a new one the server accepts from now on.
pub fn ensure_token(data_dir: &Path, id: &str) -> io::Result<()> {
    if token(data_dir, id).is_some() {
        return Ok(());
    }
    let new = read(&offered_file(data_dir, id)).unwrap_or_else(new_token);
    write_private(&token_file(data_dir, id), &new)?;
    let _ = fs::remove_file(offered_file(data_dir, id));
    Ok(())
}

/// The token to show before connecting.
pub fn offer_token(data_dir: &Path, id: &str) -> io::Result<String> {
    if let Some(t) = token(data_dir, id).or_else(|| read(&offered_file(data_dir, id))) {
        return Ok(t);
    }
    let new = new_token();
    write_private(&offered_file(data_dir, id), &new)?;
    Ok(new)
}

pub fn remove_token(data_dir: &Path, id: &str) -> io::Result<()> {
    let _ = fs::remove_file(offered_file(data_dir, id));
    match fs::remove_file(token_file(data_dir, id)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_long_private_and_kept() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(token(d.path(), "codex"), None);
        ensure_token(d.path(), "codex").unwrap();
        let first = token(d.path(), "codex").unwrap();
        assert_eq!(first.len(), 64);
        ensure_token(d.path(), "codex").unwrap();
        assert_eq!(token(d.path(), "codex").unwrap(), first);
        ensure_token(d.path(), "cursor").unwrap();
        assert_ne!(token(d.path(), "cursor").unwrap(), first);
        let mode = |p: PathBuf| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(token_file(d.path(), "codex")), 0o600);
        assert_eq!(mode(dir(d.path())), 0o700);
        remove_token(d.path(), "codex").unwrap();
        remove_token(d.path(), "codex").unwrap();
        assert_eq!(token(d.path(), "codex"), None);
    }

    #[test]
    fn an_offered_token_counts_only_after_connecting() {
        let d = tempfile::tempdir().unwrap();
        let shown = offer_token(d.path(), "other").unwrap();
        assert_eq!(offer_token(d.path(), "other").unwrap(), shown);
        assert_eq!(token(d.path(), "other"), None);
        ensure_token(d.path(), "other").unwrap();
        assert_eq!(token(d.path(), "other").unwrap(), shown);
    }

    #[test]
    fn the_port_is_remembered() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(port(d.path()), None);
        save_port(d.path(), 4321).unwrap();
        assert_eq!(port(d.path()), Some(4321));
    }

    #[test]
    fn a_folder_others_can_enter_is_not_trusted_until_it_is_closed() {
        let d = tempfile::tempdir().unwrap();
        assert!(!is_private(d.path()));
        fs::create_dir(dir(d.path())).unwrap();
        fs::set_permissions(dir(d.path()), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(!is_private(d.path()));
        lock_down(d.path()).unwrap();
        assert!(is_private(d.path()));
    }
}
