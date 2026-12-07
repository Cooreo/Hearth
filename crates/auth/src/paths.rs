//! Locating the sign-in helper and the Java runtime that runs it.
//!
//! Every path is derived from an explicit base: a configured absolute path, the
//! application data folder, or the directory of the running executable. The
//! process working directory is never consulted: it is whatever a shell,
//! shortcut or launcher happened to leave behind, it may have been deleted, and
//! on Windows a missing working directory makes process creation fail with
//! "The system cannot find the path specified" even when the program itself is
//! fine.
use std::path::{Component, Path, PathBuf};

/// How a configured Java setting is interpreted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JavaProgram {
    /// A bare program name, resolved by the operating system through PATH.
    OnPath(String),
    /// An absolute path to an executable.
    File(PathBuf),
}

impl JavaProgram {
    pub fn display(&self) -> String {
        match self {
            Self::OnPath(name) => format!("{name} (from PATH)"),
            Self::File(path) => path.display().to_string(),
        }
    }
}

/// A problem that prevents the sign-in helper from starting. The messages name
/// the exact path and what to change; they never contain raw OS error text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetupError {
    /// A configured path has a drive letter but no root, such as `C:java.exe`.
    DriveRelative {
        path: String,
    },
    JavaMissing {
        path: PathBuf,
    },
    JavaNotAFile {
        path: PathBuf,
    },
    JavaNotOnPath {
        name: String,
    },
    JavaNotExecutable {
        path: PathBuf,
    },
    JarMissing {
        tried: Vec<PathBuf>,
    },
    JarNotAFile {
        path: PathBuf,
    },
    WorkingDir {
        path: PathBuf,
    },
    Spawn {
        program: String,
        reason: &'static str,
    },
}

impl std::fmt::Display for SetupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DriveRelative { path } => write!(
                f,
                "\"{path}\" is not a full path. Enter the complete path, for example C:\\Program Files\\Java\\jdk-17\\bin\\java.exe, or clear the field to use java from PATH."
            ),
            Self::JavaMissing { path } => write!(
                f,
                "Java for the sign-in helper was not found at {}. Open Settings > Sign-in and set \"Helper Java\" to the full path of java.exe (Java 17 or newer), or clear it to use java from PATH.",
                path.display()
            ),
            Self::JavaNotAFile { path } => write!(
                f,
                "{} is not a file. Open Settings > Sign-in and set \"Helper Java\" to the java executable itself, not to a folder.",
                path.display()
            ),
            Self::JavaNotOnPath { name } => write!(
                f,
                "\"{name}\" was not found on PATH, so the sign-in helper cannot start. Install Java 17 or newer, or open Settings > Sign-in and set \"Helper Java\" to the full path of java.exe."
            ),
            Self::JavaNotExecutable { path } => write!(
                f,
                "Java at {} could not be started because the system refused permission. Check that the file is not blocked and that your antivirus allows it.",
                path.display()
            ),
            Self::JarMissing { tried } => write!(
                f,
                "The sign-in helper (auth-helper.jar) was not found. Hearth looked in: {}. Reinstall Hearth with the installer, or open Settings > Sign-in and set \"Helper jar\" to the file's location.",
                list(tried)
            ),
            Self::JarNotAFile { path } => write!(
                f,
                "The sign-in helper path {} is not a file. Open Settings > Sign-in and set \"Helper jar\" to auth-helper.jar itself.",
                path.display()
            ),
            Self::WorkingDir { path } => write!(
                f,
                "Hearth's data folder {} cannot be used as the sign-in helper's working directory. Check that the folder exists and that you can write to it.",
                path.display()
            ),
            Self::Spawn { program, reason } => write!(
                f,
                "The sign-in helper could not be started with {program} ({reason}). Open Settings > Sign-in, press Validate, and correct the helper paths."
            ),
        }
    }
}

impl std::error::Error for SetupError {}

fn list(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join("; ")
}

/// Strips surrounding whitespace and quotes from a path typed into a text field.
pub fn clean(input: &str) -> &str {
    let trimmed = input.trim();
    let unquoted = trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(trimmed);
    unquoted.trim()
}

/// True when the string names a program rather than a location, such as `java`
/// or `javaw.exe`. Such names are looked up on PATH by the operating system.
pub fn is_program_name(input: &str) -> bool {
    !input.is_empty()
        && !input.contains('/')
        && !input.contains('\\')
        && !input.contains(':')
        && Path::new(input).components().count() == 1
}

/// Interprets a configured path: absolute paths are kept, relative paths are
/// resolved against the data folder. A drive-relative path is rejected because
/// the system would resolve it against the working directory.
pub fn configured_path(input: &str, data_dir: &Path) -> Result<PathBuf, SetupError> {
    let value = clean(input);
    let path = Path::new(value);
    if matches!(path.components().next(), Some(Component::Prefix(_))) && !path.is_absolute() {
        return Err(SetupError::DriveRelative {
            path: value.to_owned(),
        });
    }
    Ok(if path.is_absolute() {
        path.to_path_buf()
    } else {
        data_dir.join(path)
    })
}

/// Interprets the "Helper Java" setting. An empty setting means `java` from PATH.
pub fn java_program(configured: &str, data_dir: &Path) -> Result<JavaProgram, SetupError> {
    let value = clean(configured);
    if value.is_empty() || is_program_name(value) {
        return Ok(JavaProgram::OnPath(if value.is_empty() {
            "java".into()
        } else {
            value.to_owned()
        }));
    }
    let path = configured_path(value, data_dir)?;
    match std::fs::metadata(&path) {
        Ok(meta) if meta.is_file() => Ok(JavaProgram::File(path)),
        Ok(_) => Err(SetupError::JavaNotAFile { path }),
        Err(_) => Err(SetupError::JavaMissing { path }),
    }
}

/// The project root of a development build, derived from the executable's own
/// location (`<root>/target/<profile>/hearth` or `<root>/target/<triple>/<profile>/hearth`).
/// Returns `None` for installed and portable builds.
pub fn dev_project_root(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    let profile = dir.file_name()?.to_str()?;
    if !matches!(profile, "debug" | "release") {
        return None;
    }
    let target = dir.parent()?;
    let root = if target.file_name().is_some_and(|n| n == "target") {
        target.parent()?
    } else if target.parent()?.file_name().is_some_and(|n| n == "target") {
        target.parent()?.parent()?
    } else {
        return None;
    };
    root.join("helper/build.gradle.kts")
        .is_file()
        .then(|| root.to_path_buf())
}

/// Every location the helper jar may live in, in priority order:
/// the explicit setting, the per-user data folder, the portable bundle or
/// installed folder next to the executable, and a development build's Gradle output.
pub fn jar_candidates(configured: &str, data_dir: &Path, exe: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if !clean(configured).is_empty() {
        if let Ok(path) = configured_path(configured, data_dir) {
            out.push(path);
        }
        return out;
    }
    out.push(data_dir.join("auth-helper.jar"));
    if let Some(exe) = exe {
        if let Some(dir) = exe.parent() {
            out.push(dir.join("auth-helper.jar"));
        }
        if let Some(root) = dev_project_root(exe) {
            out.push(root.join("helper/build/bundle/auth-helper.jar"));
            out.push(root.join("helper/build/install/auth-helper/lib/auth-helper.jar"));
        }
    }
    out
}

/// Picks the helper jar. An explicit setting is never silently ignored: if it
/// does not point at a file the result is an error naming that path.
pub fn resolve_jar(
    configured: &str,
    data_dir: &Path,
    exe: Option<&Path>,
) -> Result<PathBuf, SetupError> {
    let explicit = !clean(configured).is_empty();
    // Validate an explicit setting even when a bundled helper exists.
    if explicit {
        configured_path(configured, data_dir)?;
    }
    let tried = jar_candidates(configured, data_dir, exe);
    match tried.iter().find(|p| p.is_file()).cloned() {
        Some(path) => Ok(path),
        None if explicit => Err(SetupError::JarNotAFile {
            path: tried[0].clone(),
        }),
        None => Err(SetupError::JarMissing { tried }),
    }
}

/// The directory the helper is started in. It is always the data folder, which
/// Hearth owns, so it exists even when the launcher's own working directory does not.
pub fn working_dir(data_dir: &Path) -> Result<PathBuf, SetupError> {
    let problem = SetupError::WorkingDir {
        path: data_dir.to_path_buf(),
    };
    std::fs::create_dir_all(data_dir).map_err(|_| problem.clone())?;
    if data_dir.is_dir() {
        Ok(data_dir.to_path_buf())
    } else {
        Err(problem)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("hearth-paths-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn program_names_and_quotes() {
        assert!(is_program_name("java"));
        assert!(is_program_name("javaw.exe"));
        assert!(!is_program_name("jdk/bin/java"));
        assert!(!is_program_name("jdk\\bin\\java"));
        assert!(!is_program_name("C:java.exe"));
        assert!(!is_program_name(""));
        assert_eq!(
            clean("  \"C:\\Program Files\\Java\"  "),
            "C:\\Program Files\\Java"
        );
        assert_eq!(clean("   "), "");
    }

    #[test]
    fn empty_java_setting_means_path_lookup() {
        let data = dir("java-empty");
        assert_eq!(
            java_program("", &data),
            Ok(JavaProgram::OnPath("java".into()))
        );
        assert_eq!(
            java_program("  javaw  ", &data),
            Ok(JavaProgram::OnPath("javaw".into()))
        );
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn missing_java_path_is_reported_with_the_exact_path() {
        let data = dir("java-missing");
        let missing = data.join("no-such-directory").join("java");
        let error = java_program(&missing.display().to_string(), &data).unwrap_err();
        assert_eq!(
            error,
            SetupError::JavaMissing {
                path: missing.clone()
            }
        );
        let text = error.to_string();
        assert!(text.contains(&missing.display().to_string()), "{text}");
        assert!(text.contains("Settings > Sign-in"), "{text}");
        assert!(!text.contains("os error"), "{text}");
        std::fs::remove_dir_all(data).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_with_a_missing_directory_are_reported_as_missing() {
        let data = dir("java-windows");
        let error = java_program("C:\\nonexistent-dir\\java.exe", &data).unwrap_err();
        assert_eq!(
            error,
            SetupError::JavaMissing {
                path: PathBuf::from("C:\\nonexistent-dir\\java.exe")
            }
        );
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn relative_paths_resolve_against_the_data_folder_not_the_working_directory() {
        let data = dir("relative");
        std::fs::create_dir_all(data.join("jdk/bin")).unwrap();
        std::fs::write(data.join("jdk/bin/java"), b"#!/bin/sh\n").unwrap();
        assert_eq!(
            java_program("jdk/bin/java", &data),
            Ok(JavaProgram::File(data.join("jdk/bin/java")))
        );
        // A folder is not an executable.
        assert!(matches!(
            java_program("jdk/bin", &data),
            Err(SetupError::JavaNotAFile { .. })
        ));
        std::fs::remove_dir_all(data).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn drive_relative_paths_are_rejected() {
        let data = dir("drive");
        assert!(matches!(
            java_program("C:java.exe", &data),
            Err(SetupError::DriveRelative { .. })
        ));
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn jar_lookup_order_and_explicit_setting() {
        let data = dir("jar");
        let exe_dir = dir("jar-exe");
        let exe = exe_dir.join("hearth");
        // Nothing installed yet: every candidate is reported.
        let error = resolve_jar("", &data, Some(&exe)).unwrap_err();
        let SetupError::JarMissing { tried } = &error else {
            panic!("{error:?}");
        };
        assert_eq!(tried[0], data.join("auth-helper.jar"));
        assert_eq!(tried[1], exe_dir.join("auth-helper.jar"));
        assert!(error.to_string().contains("auth-helper.jar"));

        std::fs::write(exe_dir.join("auth-helper.jar"), b"jar").unwrap();
        assert_eq!(
            resolve_jar("", &data, Some(&exe)),
            Ok(exe_dir.join("auth-helper.jar"))
        );
        std::fs::write(data.join("auth-helper.jar"), b"jar").unwrap();
        assert_eq!(
            resolve_jar("", &data, Some(&exe)),
            Ok(data.join("auth-helper.jar"))
        );

        // An explicit setting wins and is never silently replaced by a fallback.
        let error = resolve_jar("somewhere/else.jar", &data, Some(&exe)).unwrap_err();
        assert_eq!(
            error,
            SetupError::JarNotAFile {
                path: data.join("somewhere/else.jar")
            }
        );
        std::fs::write(data.join("custom.jar"), b"jar").unwrap();
        assert_eq!(
            resolve_jar("custom.jar", &data, Some(&exe)),
            Ok(data.join("custom.jar"))
        );

        std::fs::remove_dir_all(data).unwrap();
        std::fs::remove_dir_all(exe_dir).unwrap();
    }

    #[test]
    fn development_builds_find_the_gradle_output() {
        let root = dir("dev");
        std::fs::create_dir_all(root.join("helper")).unwrap();
        std::fs::create_dir_all(root.join("target/debug")).unwrap();
        std::fs::create_dir_all(root.join("target/x86_64-pc-windows-msvc/release")).unwrap();
        std::fs::write(
            root.join("helper/build.gradle.kts"),
            b"plugins { application }",
        )
        .unwrap();
        let root = std::fs::canonicalize(&root).unwrap_or(root);
        let exe = root.join("target/debug/hearth");
        assert_eq!(dev_project_root(&exe), Some(root.clone()));
        assert_eq!(
            dev_project_root(&root.join("target/x86_64-pc-windows-msvc/release/hearth.exe")),
            Some(root.clone())
        );
        // An installed build is not a development build.
        assert_eq!(dev_project_root(Path::new("/opt/hearth/hearth")), None);
        let tried = jar_candidates("", &root, Some(&exe));
        assert!(
            tried.contains(&root.join("helper/build/bundle/auth-helper.jar")),
            "{tried:?}"
        );
        assert!(tried.contains(&root.join("helper/build/install/auth-helper/lib/auth-helper.jar")));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn working_directory_is_created() {
        let data = dir("work").join("nested/data");
        assert_eq!(working_dir(&data), Ok(data.clone()));
        assert!(data.is_dir());
        std::fs::remove_dir_all(data.parent().unwrap()).unwrap();
    }
}
