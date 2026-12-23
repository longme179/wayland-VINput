use std::env;
use std::fs::{self, Permissions};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const PACKAGING_SVG: &[u8] = include_bytes!("../packaging/wayland-vinput.svg");
const PACKAGING_DESKTOP: &str = include_str!("../packaging/wayland-vinput.desktop");
const PACKAGING_SERVICE: &str = include_str!("../packaging/wayland-vinput.service");
const PACKAGING_TRAY_SERVICE: &str = include_str!("../packaging/wayland-vinput-tray.service");
const PACKAGING_UDEV_RULES: &str = include_str!("../packaging/99-wayland-vinput.rules");

#[derive(Debug, Clone, Default)]
pub struct InstallOptions {
    pub skip_systemd: bool,
    pub home_override: Option<PathBuf>,
    pub xdg_data_override: Option<PathBuf>,
    pub xdg_config_override: Option<PathBuf>,
    pub source_exe_override: Option<PathBuf>,
}

#[derive(Debug, Clone, Default)]
pub struct UninstallOptions {
    pub purge_config: bool,
    pub skip_systemd: bool,
    pub home_override: Option<PathBuf>,
    pub xdg_data_override: Option<PathBuf>,
    pub xdg_config_override: Option<PathBuf>,
}

struct UserDirs {
    bin_dir: PathBuf,
    data_home: PathBuf,
    config_home: PathBuf,
}

fn resolve_dirs(
    home_override: Option<&Path>,
    xdg_data_override: Option<&Path>,
    xdg_config_override: Option<&Path>,
) -> Result<UserDirs, String> {
    let home = if let Some(h) = home_override {
        h.to_path_buf()
    } else {
        env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| "HOME environment variable is not set".to_string())?
    };

    let data_home = if let Some(d) = xdg_data_override {
        d.to_path_buf()
    } else if let Some(d) = env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        PathBuf::from(d)
    } else {
        home.join(".local/share")
    };

    let config_home = if let Some(c) = xdg_config_override {
        c.to_path_buf()
    } else if let Some(c) = env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        PathBuf::from(c)
    } else {
        home.join(".config")
    };

    Ok(UserDirs {
        bin_dir: home.join(".local/bin"),
        data_home,
        config_home,
    })
}

fn write_file_mode(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_file_name(format!(
        ".{}.{}.tmp",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("vinput"),
        std::process::id()
    ));
    let res = (|| -> io::Result<()> {
        fs::write(&tmp, bytes)?;
        fs::set_permissions(&tmp, Permissions::from_mode(mode))?;
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

fn copy_binary_atomic(src: &Path, dst: &Path) -> io::Result<()> {
    if let (Ok(c_src), Ok(c_dst)) = (fs::canonicalize(src), fs::canonicalize(dst))
        && c_src == c_dst
    {
        return Ok(());
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = dst.with_file_name(format!(".wayland-vinput.{}.tmp", std::process::id()));
    let res = (|| -> io::Result<()> {
        fs::copy(src, &tmp)?;
        fs::set_permissions(&tmp, Permissions::from_mode(0o755))?;
        fs::rename(&tmp, dst)?;
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

fn user_in_input_group() -> bool {
    let Ok(output) = Command::new("id").arg("-nG").output() else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .any(|g| g == "input")
}

fn run_quiet(program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn install_user(opts: &InstallOptions) -> Result<String, String> {
    let dirs = resolve_dirs(
        opts.home_override.as_deref(),
        opts.xdg_data_override.as_deref(),
        opts.xdg_config_override.as_deref(),
    )?;

    let src_exe = if let Some(src) = &opts.source_exe_override {
        src.clone()
    } else {
        env::current_exe().map_err(|err| format!("could not locate current executable: {err}"))?
    };

    let bin_dst = dirs.bin_dir.join("wayland-vinput");
    let app_dst = dirs.data_home.join("applications/wayland-vinput.desktop");
    let icon_dst = dirs
        .data_home
        .join("icons/hicolor/scalable/apps/wayland-vinput.svg");
    let udev_dst = dirs.data_home.join("wayland-vinput/99-wayland-vinput.rules");
    let unit_dir = dirs.config_home.join("systemd/user");

    copy_binary_atomic(&src_exe, &bin_dst)
        .map_err(|err| format!("failed to install binary to {}: {err}", bin_dst.display()))?;
    write_file_mode(&app_dst, PACKAGING_DESKTOP.as_bytes(), 0o644)
        .map_err(|err| format!("failed to write {}: {err}", app_dst.display()))?;
    write_file_mode(&icon_dst, PACKAGING_SVG, 0o644)
        .map_err(|err| format!("failed to write {}: {err}", icon_dst.display()))?;
    write_file_mode(&udev_dst, PACKAGING_UDEV_RULES.as_bytes(), 0o644)
        .map_err(|err| format!("failed to write {}: {err}", udev_dst.display()))?;
    write_file_mode(
        &unit_dir.join("wayland-vinput.service"),
        PACKAGING_SERVICE.as_bytes(),
        0o644,
    )
    .map_err(|err| format!("failed to write daemon service unit: {err}"))?;
    write_file_mode(
        &unit_dir.join("wayland-vinput-tray.service"),
        PACKAGING_TRAY_SERVICE.as_bytes(),
        0o644,
    )
    .map_err(|err| format!("failed to write tray service unit: {err}"))?;

    let legacy_gui_dir = dirs.data_home.join("wayland-vinput/gui");
    let _ = fs::remove_dir_all(&legacy_gui_dir);
    let _ = fs::remove_file(unit_dir.join("wayland-vinput-candidates.service"));

    let hicolor_dir = dirs.data_home.join("icons/hicolor");
    if let Some(hicolor_str) = hicolor_dir.to_str() {
        let _ = run_quiet("gtk-update-icon-cache", &["-f", "-t", hicolor_str]);
    }

    let mut report = format!(
        "Installed wayland-vinput into {} and {}.",
        dirs.bin_dir.display(),
        dirs.data_home.display()
    );

    let needs_priv_setup =
        !user_in_input_group() || !Path::new("/etc/udev/rules.d/99-wayland-vinput.rules").exists();

    if needs_priv_setup && !opts.skip_systemd {
        report.push_str(&format!(
            "\n\nOne-time system permission setup required (run once, then reboot):\n  sudo install -Dm644 \"{}\" /etc/udev/rules.d/99-wayland-vinput.rules\n  sudo modprobe uinput\n  sudo udevadm control --reload-rules\n  sudo udevadm trigger --sysname-match=uinput\n  sudo usermod -aG input \"$USER\"\n\nAfter rebooting, enable the services:\n  systemctl --user daemon-reload\n  systemctl --user enable --now wayland-vinput.service wayland-vinput-tray.service",
            udev_dst.display()
        ));
    } else if !opts.skip_systemd {
        let _ = run_quiet("systemctl", &["--user", "daemon-reload"]);
        let _ = run_quiet(
            "systemctl",
            &["--user", "disable", "--now", "wayland-vinput-candidates.service"],
        );
        if run_quiet(
            "systemctl",
            &[
                "--user",
                "enable",
                "--now",
                "wayland-vinput.service",
                "wayland-vinput-tray.service",
            ],
        ) {
            report.push_str(
                "\nServices enabled and started: wayland-vinput.service, wayland-vinput-tray.service",
            );
        }
    }

    Ok(report)
}

pub fn uninstall_user(opts: &UninstallOptions) -> Result<String, String> {
    let dirs = resolve_dirs(
        opts.home_override.as_deref(),
        opts.xdg_data_override.as_deref(),
        opts.xdg_config_override.as_deref(),
    )?;
    let unit_dir = dirs.config_home.join("systemd/user");

    if !opts.skip_systemd {
        let _ = run_quiet(
            "systemctl",
            &[
                "--user",
                "disable",
                "--now",
                "wayland-vinput-tray.service",
                "wayland-vinput.service",
            ],
        );
        let _ = run_quiet(
            "systemctl",
            &["--user", "disable", "--now", "wayland-vinput-candidates.service"],
        );
    }

    let _ = fs::remove_file(unit_dir.join("wayland-vinput.service"));
    let _ = fs::remove_file(unit_dir.join("wayland-vinput-tray.service"));
    let _ = fs::remove_file(unit_dir.join("wayland-vinput-candidates.service"));

    if !opts.skip_systemd {
        let _ = run_quiet("systemctl", &["--user", "daemon-reload"]);
    }

    let _ = fs::remove_file(dirs.bin_dir.join("wayland-vinput"));
    let _ = fs::remove_file(dirs.data_home.join("applications/wayland-vinput.desktop"));
    let _ = fs::remove_file(
        dirs.data_home
            .join("icons/hicolor/scalable/apps/wayland-vinput.svg"),
    );
    let _ = fs::remove_dir_all(dirs.data_home.join("wayland-vinput"));

    let hicolor_dir = dirs.data_home.join("icons/hicolor");
    if hicolor_dir.is_dir()
        && let Some(hicolor_str) = hicolor_dir.to_str()
    {
        let _ = run_quiet("gtk-update-icon-cache", &["-f", "-t", hicolor_str]);
    }

    if opts.purge_config {
        let _ = fs::remove_dir_all(dirs.config_home.join("wayland-vinput"));
    }

    let mut report = "Removed wayland-vinput user files.".to_string();
    if Path::new("/etc/udev/rules.d/99-wayland-vinput.rules").exists() {
        report.push_str(
            "\nOptional system cleanup: sudo rm -f /etc/udev/rules.d/99-wayland-vinput.rules && sudo udevadm control --reload-rules",
        );
    }
    Ok(report)
}
