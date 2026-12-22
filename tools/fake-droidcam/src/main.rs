//! `cargo run -p fake-droidcam -- --port 4801 --name "Kitchen phone" --mdns`

use std::net::{Ipv4Addr, SocketAddr};

use fake_droidcam::{FakeDroidCam, Options, Torch};

const USAGE: &str = "fake-droidcam [--port 4747] [--name NAME] [--fps 15] [--battery 80]
    [--torch ready|pro|none] [--busy]
    [--mdns] [--type _auifakecam._tcp.local.] [--real-type]

--real-type advertises the fake as a real DroidCam phone; --type and --real-type need --mdns.";

struct Args {
    options: Options,
    port: u16,
    mdns: bool,
    busy: bool,
}

/// `None`: an unknown flag or a bad value.
fn parse(mut args: impl Iterator<Item = String>) -> Option<Args> {
    let mut parsed = Args {
        options: Options::default(),
        port: 4747,
        mdns: false,
        busy: false,
    };
    while let Some(flag) = args.next() {
        let options = &mut parsed.options;
        match flag.as_str() {
            "--port" => parsed.port = args.next()?.parse().ok()?,
            "--name" => options.name = args.next()?,
            "--fps" => options.fps = args.next()?.parse().ok()?,
            "--battery" => options.battery = args.next()?.parse().ok()?,
            "--torch" => {
                options.torch = match args.next()?.as_str() {
                    "ready" => Torch::Ready,
                    "pro" => Torch::Pro,
                    "none" => Torch::None,
                    _ => return None,
                }
            }
            "--type" => options.service_type = args.next()?,
            "--real-type" => options.service_type = "_droidcamobs._tcp.local.".into(),
            "--mdns" => parsed.mdns = true,
            "--busy" => parsed.busy = true,
            _ => return None,
        }
    }
    Some(parsed)
}

#[tokio::main]
async fn main() {
    let Some(args) = parse(std::env::args().skip(1)) else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };
    let name = args.options.name.clone();
    let addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, args.port));
    let phone = FakeDroidCam::start(args.options, addr, args.mdns).await;
    phone.set_busy(args.busy);
    println!("{name}: http://127.0.0.1:{}/video/640x480", phone.port());
    let _ = tokio::signal::ctrl_c().await;
    phone.stop().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Option<Args> {
        parse(line.split_whitespace().map(String::from))
    }

    #[test]
    fn flags() {
        let line = "--port 4801 --name Kitchen --torch pro --battery 9 --fps 30 --real-type --busy";
        let parsed = args(line).unwrap();
        assert_eq!((parsed.port, parsed.mdns, parsed.busy), (4801, false, true));
        let options = parsed.options;
        assert_eq!((options.fps, options.battery), (30, 9));
        assert_eq!(options.name, "Kitchen");
        assert_eq!(options.torch, Torch::Pro);
        assert_eq!(options.service_type, "_droidcamobs._tcp.local.");
        for bad in ["--port", "--port x", "--torch maybe", "--nope"] {
            assert!(args(bad).is_none(), "{bad}");
        }
    }
}
