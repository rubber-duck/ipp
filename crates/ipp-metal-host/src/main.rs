//! The native WebSocket distribution that submits offscreen Metal frames.

#[cfg(all(target_os = "macos", feature = "instrumentation"))]
#[global_allocator]
static ALLOCATOR: ipp_core::profiling::CountingAllocator = ipp_core::profiling::CountingAllocator;

#[cfg(target_os = "macos")]
mod cef;
#[cfg(target_os = "macos")]
mod host_services;
#[cfg(all(target_os = "macos", feature = "instrumentation"))]
mod presentation_testing;
#[cfg(target_os = "macos")]
mod webkit;
#[cfg(target_os = "macos")]
mod webkit_input;

#[cfg(target_os = "macos")]
fn run() -> Result<(), Box<dyn std::error::Error>> {
    use std::{
        io::{self, Write},
        net::{SocketAddr, TcpListener},
        path::PathBuf,
    };

    let mut bind = "127.0.0.1:0".parse::<SocketAddr>()?;
    let mut read_sources = Vec::new();
    let mut http_prefixes = Vec::new();
    let mut uncapped = false;
    let mut cef = None;
    let mut pages = Vec::new();
    let mut webkit_root = None;
    let mut webkit_input = false;
    let mut webkit_https = false;
    let mut webkit_fps = None;
    let mut webkit_pages = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bind" => bind = args.next().ok_or("--bind requires an IP:PORT")?.parse()?,
            "--io-read" => {
                let prefix = args
                    .next()
                    .ok_or("--io-read requires a prefix and directory")?;
                let directory = args.next().ok_or("--io-read requires a directory")?;
                read_sources.push((prefix, PathBuf::from(directory)));
            }
            "--http-prefix" => {
                http_prefixes.push(args.next().ok_or("--http-prefix requires a prefix")?)
            }
            "--webkit" => {
                if webkit_root.is_some() {
                    return Err("--webkit accepts one page directory".into());
                }
                webkit_root = Some(PathBuf::from(
                    args.next().ok_or("--webkit requires a page directory")?,
                ));
            }
            "--webkit-input" => webkit_input = true,
            "--webkit-https" => webkit_https = true,
            "--webkit-fps" => {
                let fps = args
                    .next()
                    .and_then(|s| s.parse::<u32>().ok())
                    .filter(|fps| (1..=60).contains(fps))
                    .ok_or("--webkit-fps requires an integer from 1 to 60")?;
                if webkit_fps.replace(fps).is_some() {
                    return Err("--webkit-fps accepts one rate".into());
                }
            }
            "--webkit-page" => {
                let name = args
                    .next()
                    .ok_or("--webkit-page requires a source and local HTML page")?;
                let path = args
                    .next()
                    .ok_or("--webkit-page requires a source and local HTML page")?;
                webkit_pages.push((name, PathBuf::from(path)));
            }
            "--cef" => {
                let engine = args
                    .next()
                    .ok_or("--cef requires engine and page directories")?
                    .into();
                let root = args
                    .next()
                    .ok_or("--cef requires engine and page directories")?
                    .into();
                cef = Some(cef::CefSetup {
                    engine,
                    root,
                    pages: Vec::new(),
                });
            }
            "--cef-page" => {
                let name = args
                    .next()
                    .ok_or("--cef-page requires a source and local HTML page")?;
                let path = args
                    .next()
                    .ok_or("--cef-page requires a source and local HTML page")?
                    .into();
                pages.push((name, path));
            }
            #[cfg(feature = "instrumentation")]
            "--simulate-device-recovery-after-frame" => presentation_testing::configure(
                args.next()
                    .ok_or("recovery test requires a frame count")?
                    .parse()?,
            )?,
            "--uncapped" => uncapped = true,
            _ => return Err(format!("unknown argument: {arg}").into()),
        }
    }
    if !bind.ip().is_loopback() {
        return Err("the offscreen Metal Host requires a loopback address".into());
    }

    if webkit_https && !webkit_input {
        return Err("--webkit-https requires --webkit-input".into());
    }

    if let Some(root) = webkit_root {
        if cef.is_some() || !pages.is_empty() {
            return Err("choose one browser provider, --webkit or --cef".into());
        }
        if webkit_pages.is_empty() && !webkit_input {
            return Err("--webkit requires --webkit-page or --webkit-input".into());
        }
        webkit::configure(webkit::Setup {
            root,
            pages: webkit_pages,
            input: webkit_input,
            https: webkit_https,
            parent: std::ptr::null_mut(),
            capture_interval: std::time::Duration::from_secs(1) / webkit_fps.unwrap_or(30),
        });
    } else if webkit_input {
        return Err("--webkit-input requires --webkit".into());
    } else if webkit_fps.is_some() {
        return Err("--webkit-fps requires --webkit".into());
    } else if !webkit_pages.is_empty() {
        return Err("--webkit-page requires --webkit".into());
    }

    if let Some(mut setup) = cef {
        setup.pages = pages;
        host_services::set_cef(setup)?;
    } else if !pages.is_empty() {
        return Err("--cef-page requires --cef".into());
    }
    host_services::set_read_sources(read_sources)?;
    ipp_server::diagnostics::install(ipp_server::diagnostics::level_from_env()?, 0);
    ipp_server::websocket::serve_with_services::<host_services::MetalHostServices>(
        TcpListener::bind(bind)?,
        ipp_server::websocket::ServeOptions {
            http_prefixes,
            uncapped,
            ..Default::default()
        },
        |address, services| {
            let presentation = services.listen(address.ip())?;
            println!(
                "{{\"event\":\"ready\",\"url\":\"ws://{address}\",\"presentation\":\"ws://{presentation}\"}}"
            );
            io::stdout().flush()
        },
    )?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn main() {
    if let Err(error) = run() {
        eprintln!("ipp-metal-host: {error}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("ipp-metal-host requires macOS");
    std::process::exit(1);
}
