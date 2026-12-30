//! Linux workers get a private filesystem and PID namespace. Only the
//! network worker shares the host network. Only the GPU gets device nodes.
//! If bubblewrap or namespaces are unavailable the worker cannot start.

use std::io;
use std::process::Command;

pub fn program(what: &str, _: &str) -> io::Result<Command> {
    let mut c = sandbox(what)?;
    c.arg(what);
    Ok(c)
}

fn sandbox(what: &str) -> io::Result<Command> {
    let mut c = Command::new("/usr/bin/bwrap");
    c.env_clear()
        .args(["--unshare-all", "--die-with-parent", "--new-session"])
        .args(["--cap-drop", "ALL", "--chdir", "/"])
        .args(["--dev", "/dev", "--proc", "/proc"])
        .args(["--ro-bind", "/usr/lib", "/usr/lib"])
        .args(["--symlink", "usr/lib", "/lib"])
        .args(["--ro-bind-try", "/usr/lib64", "/usr/lib64"])
        .args(["--symlink", "usr/lib64", "/lib64"])
        .args(["--ro-bind-try", "/etc/ld.so.cache", "/etc/ld.so.cache"])
        .arg("--ro-bind")
        .arg(std::env::current_exe()?)
        .arg("/engine");
    let read = |c: &mut Command, path: &str| {
        c.args(["--ro-bind-try", path, path]);
    };
    match what {
        "net" => {
            c.arg("--share-net");
            for path in [
                "/etc/resolv.conf",
                "/etc/hosts",
                "/etc/nsswitch.conf",
                "/etc/services",
            ] {
                read(&mut c, path);
            }
        }
        "page" => {
            read(&mut c, crate::emoji::NOTO);
            read(&mut c, "/etc/localtime");
            read(&mut c, "/usr/share/zoneinfo");
            let av1 = crate::broker::AV1;
            c.env(av1, std::env::var(av1).unwrap_or_default());
        }
        "gpu" => {
            for path in [
                "/usr/share/glvnd/egl_vendor.d",
                "/usr/share/drirc.d",
                "/sys/devices",
                "/sys/dev",
                "/sys/class/drm",
                "/sys/bus/pci",
            ] {
                read(&mut c, path);
            }
            for path in ["/dev/nvidiactl", "/dev/nvidia-modeset", "/dev/nvidia-uvm"] {
                c.args(["--dev-bind-try", path, path]);
            }
            for prefix in ["/dev/dri/renderD", "/dev/nvidia"] {
                let parent = std::path::Path::new(prefix).parent().unwrap();
                for node in std::fs::read_dir(parent).into_iter().flatten().flatten() {
                    let path = node.path();
                    if let Some(s) = path.to_str().and_then(|p| p.strip_prefix(prefix)) {
                        if s.parse::<u32>().is_ok() {
                            c.arg("--dev-bind-try").arg(&path).arg(&path);
                        }
                    }
                }
            }
        }
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    }
    c.args(["--remount-ro", "/", "--", "/engine"]);
    Ok(c)
}

/// Bubblewrap shares the network namespace with this worker. Limit the
/// destinations returned to the socket dialer to remote HTTPS endpoints.
pub fn remote(host: &str, port: u16) -> Result<Vec<std::net::SocketAddr>, ()> {
    if port != 443 {
        return Err(());
    }
    let addresses = crate::names::look_up(host, port)?;
    if addresses.iter().any(|a| {
        let ip = a.ip().to_canonical();
        ip.is_unspecified() || ip.is_loopback()
    }) {
        return Err(());
    }
    Ok(addresses)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_network_worker_returns_only_remote_https_destinations() {
        for host in [
            "localhost",
            "127.0.0.1",
            "::1",
            "::ffff:127.0.0.1",
            "0.0.0.0",
            "::",
        ] {
            assert!(remote(host, 443).is_err());
        }
        assert!(remote("192.0.2.1", 80).is_err());
        assert!(remote("192.0.2.1", 443).is_ok());
    }

    #[test]
    fn the_gpu_compiles_a_shader_inside_its_sandbox() {
        let done = sandbox("gpu")
            .unwrap()
            .args(["--exact", "gpu::tests::a_shader_is_compiled_and_draws"])
            .status()
            .unwrap();
        assert!(done.success());
    }

    #[test]
    fn the_page_has_neither_the_host_files_nor_the_host_network() {
        if std::env::var_os("SMALT_TEST_ISOLATED").is_some() {
            assert!(!std::path::Path::new("/etc/hosts").exists());
            assert!(!std::path::Path::new("/dev/nvidiactl").exists());
            assert!(!std::path::Path::new("/dev/dri").exists());
            assert!(
                std::net::TcpStream::connect(std::env::var("SMALT_TEST_ISOLATED").unwrap())
                    .is_err()
            );
            return;
        }
        let local = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let done = sandbox("page")
            .unwrap()
            .env(
                "SMALT_TEST_ISOLATED",
                local.local_addr().unwrap().to_string(),
            )
            .args([
                "--exact",
                "linux::tests::the_page_has_neither_the_host_files_nor_the_host_network",
            ])
            .status()
            .unwrap();
        assert!(done.success());
    }
}
