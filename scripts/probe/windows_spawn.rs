// Temporary diagnostic: which Windows conditions produce "The system cannot find the
// path specified. (os error 3)" when spawning the sign-in helper?
use std::path::PathBuf;
use std::process::Command;

fn show(label: &str, result: std::io::Result<std::process::Child>) {
    match result {
        Ok(mut child) => match child.wait() {
            Ok(status) => println!("{label} => SPAWNED, {status:?}"),
            Err(e) => println!("{label} => SPAWNED, wait failed: {e}"),
        },
        Err(e) => println!(
            "{label} => ERROR kind={:?} raw={:?} display={e}",
            e.kind(),
            e.raw_os_error()
        ),
    }
}

fn main() {
    let tmp = std::env::temp_dir().join("hearth-spawn-probe");
    let _ = std::fs::remove_dir_all(&tmp);
    let good = tmp.join("good");
    std::fs::create_dir_all(&good).unwrap();
    let gone = tmp.join("gone");
    std::fs::create_dir_all(&gone).unwrap();
    let cmd = PathBuf::from(r"C:\Windows\System32\cmd.exe");
    println!("os={}", std::env::consts::OS);
    println!("initial cwd={:?}", std::env::current_dir());
    show("abs exe, valid cwd", Command::new(&cmd).arg("/c").arg("exit 0").spawn());
    show("java name, valid cwd", Command::new("java").arg("-version").spawn());
    show(
        "java name + missing jar, valid cwd",
        Command::new("java").arg("-jar").arg(r"C:\nonexistent-dir\auth-helper.jar").spawn(),
    );
    show("missing dir exe, valid cwd", Command::new(r"C:\nonexistent-dir\java.exe").spawn());
    show("missing file exe, valid cwd", Command::new(good.join("nope.exe")).spawn());
    show("relative exe, valid cwd", Command::new(r".\nope.exe").spawn());
    std::env::set_current_dir(&gone).unwrap();
    std::fs::remove_dir(&gone).unwrap();
    println!("cwd now={:?} (directory deleted)", std::env::current_dir());
    show("abs exe, deleted cwd", Command::new(&cmd).arg("/c").arg("exit 0").spawn());
    show("java name, deleted cwd", Command::new("java").arg("-version").spawn());
    show(
        "abs exe + explicit current_dir, deleted cwd",
        Command::new(&cmd).arg("/c").arg("exit 0").current_dir(&good).spawn(),
    );
    show(
        "java name + explicit current_dir, deleted cwd",
        Command::new("java").arg("-version").current_dir(&good).spawn(),
    );
    show(
        "missing dir exe + explicit current_dir, deleted cwd",
        Command::new(r"C:\nonexistent-dir\java.exe").current_dir(&good).spawn(),
    );
    show(
        "relative exe + explicit current_dir, deleted cwd",
        Command::new(r".\nope.exe").current_dir(&good).spawn(),
    );
}
