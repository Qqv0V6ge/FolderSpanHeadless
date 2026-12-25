use super::{FilePolicy, Session, within};
use std::collections::BTreeMap;
use std::path::PathBuf;

impl FilePolicy {
    pub(crate) fn rule_directories(&self, session: &Session) -> BTreeMap<&'static str, PathBuf> {
        let pictures = dirs::picture_dir();
        self.visible_directories(
            session,
            [
                ("home", dirs::home_dir()),
                ("documents", dirs::document_dir()),
                ("downloads", dirs::download_dir()),
                ("pictures", pictures.clone()),
                ("photos", pictures),
                ("videos", dirs::video_dir()),
                ("music", dirs::audio_dir()),
                ("shared", dirs::public_dir()),
                ("temporary", Some(std::env::temp_dir())),
            ],
        )
    }

    fn visible_directories(
        &self,
        session: &Session,
        candidates: impl IntoIterator<Item = (&'static str, Option<PathBuf>)>,
    ) -> BTreeMap<&'static str, PathBuf> {
        candidates
            .into_iter()
            .filter_map(|(name, path)| {
                let path = path?;
                if !path.is_absolute()
                    || path.parent().is_none()
                    || path.to_str().is_none()
                    || within(&path, &session.cache)
                    || crate::runtime::config::canonical_path(&path).ok()? != path
                    || (name != "home" && Some(&path) == dirs::home_dir().as_ref())
                {
                    return None;
                }
                // Open every component through the same no-follow policy used by actual file operations.
                self.directory(&path, session).ok()?.entries().ok()?;
                Some((name, path))
            })
            .collect()
    }
}

#[cfg(unix)]
pub(super) fn writable(dir: &cap_std::fs::Dir) -> bool {
    use std::os::fd::AsRawFd;
    // The descriptor is held for the call and "." is a static, nul-terminated path.
    unsafe { libc::faccessat(dir.as_raw_fd(), c".".as_ptr(), libc::W_OK | libc::X_OK, 0) == 0 }
}

#[cfg(not(unix))]
pub(super) fn writable(dir: &cap_std::fs::Dir) -> bool {
    dir.dir_metadata()
        .is_ok_and(|m| !m.permissions().readonly())
}

pub(crate) fn os_version() -> String {
    #[cfg(target_os = "linux")]
    let version = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    #[cfg(target_os = "macos")]
    let version = std::process::Command::new("/usr/bin/sw_vers")
        .arg("-productVersion")
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .unwrap_or_default();
    #[cfg(windows)]
    let version = {
        #[repr(C)]
        struct Version {
            size: u32,
            major: u32,
            minor: u32,
            build: u32,
            platform: u32,
            service_pack: [u16; 128],
        }
        #[link(name = "ntdll")]
        unsafe extern "system" {
            fn RtlGetVersion(info: *mut Version) -> i32;
        }
        // OSVERSIONINFOW is a fixed layout of integers and UTF-16 code units.
        let mut info: Version = unsafe { std::mem::zeroed() };
        info.size = std::mem::size_of::<Version>() as u32;
        if unsafe { RtlGetVersion(&mut info) } == 0 {
            format!("{}.{}.{}", info.major, info.minor, info.build)
        } else {
            String::new()
        }
    };
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    let version = String::new();
    version.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::access::{Access, DirectoryGrant};

    #[test]
    fn rule_candidates_obey_session_and_directory_permissions() {
        let temp = tempfile::tempdir().unwrap();
        let root = crate::runtime::config::canonical_path(temp.path()).unwrap();
        let allowed = root.join("文档");
        let private = root.join("private");
        std::fs::create_dir_all(&allowed).unwrap();
        std::fs::create_dir_all(&private).unwrap();
        let access = Access::Scoped {
            features: Default::default(),
            directories: vec![DirectoryGrant {
                path: allowed.clone(),
                write: false,
            }],
        };
        let session = Session::with_access(&private, access, None).unwrap();
        let policy = FilePolicy {
            private: vec![private.clone()],
        };
        let full = Session::new(&private).unwrap();
        let volume = root.ancestors().last().unwrap().to_owned();
        assert!(
            policy
                .visible_directories(&full, [("photos", Some(volume))])
                .is_empty()
        );
        let map = policy.visible_directories(
            &session,
            [
                ("home", Some(root)),
                ("documents", Some(allowed.clone())),
                ("shared", Some(allowed.clone())),
                ("downloads", Some(allowed.join("missing"))),
                ("temporary", Some(session.cache.clone())),
                ("pictures", Some(private)),
            ],
        );
        assert_eq!(
            map,
            BTreeMap::from([("documents", allowed.clone()), ("shared", allowed.clone())])
        );
        let query = format!(
            "/api/web-ui/platform/files/directory-writable?path={}&probe=false",
            url::form_urlencoded::byte_serialize(allowed.to_str().unwrap().as_bytes())
                .collect::<String>()
        );
        assert_eq!(
            policy.handle("GET", &query, &[], &session).unwrap().body,
            b"false"
        );
        #[cfg(unix)]
        {
            let link = allowed.join("alias");
            std::os::unix::fs::symlink(&session.cache, &link).unwrap();
            assert!(
                policy
                    .visible_directories(&session, [("photos", Some(link))])
                    .is_empty()
            );
        }
    }
}
