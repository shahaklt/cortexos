use cortexos::Record;
use std::{error::Error, path::PathBuf};

const USAGE: &str = "Usage: cortexos <database> [FTS5 query | --import-shell-history <format> <path> | --import-git <repo> | --watch-files <root>]
       cortexos --default-record [options]   use the default record location
       cortexos agent|background|backup|grab|open|mcp [args]
       cortexos --help | -h                  show this text";

fn main() -> Result<(), Box<dyn Error>> {
    {
        let first: Vec<String> = std::env::args().skip(1).take(1).collect();
        match first.first().map(String::as_str) {
            Some("agent") => return agent(std::env::args().skip(2).collect()),
            // `cortexos background install|uninstall|status`: record at every sign-in.
            Some("background") => {
                let action = std::env::args().nth(2).unwrap_or_else(|| "status".into());
                let output = match action.as_str() {
                    "install" => serde_json::json!({"installed": cortexos::background::install(&std::env::current_exe()?)?}),
                    "uninstall" => serde_json::json!({"uninstalled": cortexos::background::uninstall()?}),
                    "status" => serde_json::json!({"installed": cortexos::background::installed()}),
                    _ => return Err("Usage: cortexos background install|uninstall|status".into()),
                };
                println!("{output}");
                return Ok(());
            }
            // `cortexos backup setup|now|status|verify|restore|off`: encrypted snapshots of the record.
            Some("backup") => return backup_cli(std::env::args().skip(2).collect()),
            // `cortexos grab [--delay N] | list [days] [words] | hotkey <keys>|off`: on-demand screen text.
            Some("grab") => return grab_cli(std::env::args().skip(2).collect()),
            // `cortexos open [body]`: opens the desktop app; `body` starts on the brain and spinal cord.
            Some("open") => return open_desktop(std::env::args().nth(2).as_deref()),
            // `cortexos mcp`: the MCP server on the default record, for agents' configs.
            Some("mcp") => {
                let record = Record::open(&cortexos::record_location::default_record_path()?)?;
                cortexos::mcp::serve(&record, std::io::stdin().lock(), std::io::stdout().lock())?;
                return Ok(());
            }
            _ => {}
        }
    }
    if matches!(std::env::args().nth(1).as_deref(), Some("--help" | "-h")) {
        println!("{USAGE}");
        return Ok(());
    }
    let mut arguments = std::env::args_os().skip(1).peekable();
    let Some(path) = arguments.next().map(PathBuf::from) else {
        eprintln!("{USAGE}");
        std::process::exit(2);
    };
    let path = match path.to_str() {
        Some("--record-path") => {
            let explicit = arguments.next().map(PathBuf::from);
            if arguments.next().is_some() {
                return Err("Expected at most one database path".into());
            }
            let location = if let Some(explicit) = explicit {
                cortexos::record_location::check_sync_location(&explicit)?;
                explicit
            } else {
                cortexos::record_location::default_record_path()?
            };
            println!("{}", serde_json::to_string(&location)?);
            return Ok(());
        }
        Some("--default-record") => cortexos::record_location::default_record_path()?,
        _ => path,
    };
    #[cfg(target_os = "linux")]
    if path.as_os_str() == "shell" {
        let database = arguments
            .next()
            .map(PathBuf::from)
            .ok_or("Usage: cortexos shell <database>")?;
        if arguments.next().is_some() {
            return Err("Unexpected argument after database path".into());
        }
        let status =
            cortexos::terminal_capture::run(&database).map_err(std::io::Error::other)?;
        std::process::exit(status.code().unwrap_or(1));
    }
    if arguments.peek().is_some_and(|arg| arg == "--record-encryption") {
        if arguments.count() != 1 {
            return Err("Unexpected argument after --record-encryption".into());
        }
        cortexos::record_location::check_sync_location(&path)?;
        let (gnome_marker, baloo_excluded) = cortexos::record_location::index_exclusions(&path);
        // On Windows the first flag is FILE_ATTRIBUTE_NOT_CONTENT_INDEXED and on macOS the
        // Spotlight marker; "platform" tells the desktop which checks to show.
        println!("{}", serde_json::json!({
            "platform": std::env::consts::OS,
            "status": cortexos::record_encryption::status(&path),
            "gnome_marker": gnome_marker,
            "indexer_excluded": gnome_marker,
            "baloo_excluded": baloo_excluded,
            "backup": cortexos::backup::quick_status(&path),
        }));
        return Ok(());
    }
    if arguments.peek().is_some_and(|arg| arg == "--platform-status") {
        if arguments.count() != 1 {
            return Err("Unexpected argument after --platform-status".into());
        }
        cortexos::record_location::check_sync_location(&path)?;
        println!(
            "{}",
            serde_json::to_string(&cortexos::platform::platform_report(&path))?
        );
        return Ok(());
    }
    let record = Record::open(&path)?;
    if let Some(query) = arguments.next() {
        // Long-running capture yields to everything else, games included.
        if query.to_str().is_some_and(|q| q.starts_with("--watch-") || q == "--capture-shell" || q == "--link-serve") {
            cortexos::low_load::enter_background();
        }
        if query == "--watch-all" {
            // Everything this device has turned on, at idle priority (see src/background.rs).
            println!("Recording in the background");
            cortexos::background::run_all(&record);
            return Ok(());
        }
        if query == "--review-list" {
            let run: i64 = arguments.next().and_then(|arg| arg.into_string().ok())
                .ok_or("Expected a run ID or zero")?.parse()?;
            let state = arguments.next().and_then(|arg| arg.into_string().ok())
                .ok_or("Expected pending or decided")?;
            let offset: u32 = arguments.next().and_then(|arg| arg.into_string().ok())
                .ok_or("Expected an offset")?.parse()?;
            if run < 0 || !matches!(state.as_str(), "pending" | "decided") || arguments.next().is_some() {
                return Err("Invalid review filter".into());
            }
            let rows = record.review_items((run != 0).then_some(run), state == "decided", offset, 100)?;
            println!("{}", serde_json::to_string(&rows)?);
            return Ok(());
        }
        if query == "--review-decide" {
            use cortexos::review::ReviewDecision;
            let decision = match arguments.next().as_deref().and_then(std::ffi::OsStr::to_str) {
                Some("accept") => ReviewDecision::Accept,
                Some("reject") => ReviewDecision::Reject,
                Some("undo") => ReviewDecision::Undo,
                _ => return Err("Expected accept, reject or undo".into()),
            };
            let ids = arguments.map(|arg| arg.into_string().ok()
                .and_then(|text| text.parse::<i64>().ok()).filter(|id| *id > 0)
                .ok_or("Expected positive review IDs"))
                .collect::<Result<Vec<_>, _>>()?;
            if ids.is_empty() || ids.len() > 100 {
                return Err("Expected 1 to 100 review IDs".into());
            }
            println!("{}", serde_json::json!({"changed": record.review_decide(&ids, decision)?}));
            return Ok(());
        }
        if query == "--retention" {
            if arguments.next().is_some() {
                return Err("Expected retention arguments as JSON on stdin".into());
            }
            let arguments = serde_json::from_reader(std::io::stdin().lock())?;
            let result = record.retention_action(arguments).map_err(std::io::Error::other)?;
            println!("{}", serde_json::to_string(&result)?);
            return Ok(());
        }
        if query == "--add-note" {
            use std::io::Read;
            if arguments.next().is_some() {
                return Err("Expected note text on stdin".into());
            }
            let mut text = String::new();
            std::io::stdin().lock().read_to_string(&mut text)?;
            if text.trim().is_empty() {
                return Err("Write something before saving the note".into());
            }
            println!("{}", serde_json::json!({"id": record.write_user_note(&text, "desktop-note")?}));
            return Ok(());
        }
        if query == "--seed-demo" {
            let start: i64 = arguments.next().and_then(|arg| arg.into_string().ok())
                .ok_or("Expected demo start time")?.parse()?;
            if arguments.next().is_some() {
                return Err("Unexpected demo argument".into());
            }
            println!("{}", serde_json::json!({"seeded": record.seed_demo(start)?}));
            return Ok(());
        }
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if query == "--ocr-backfill" {
            if arguments.next().is_some() {
                return Err("Unexpected OCR backfill argument".into());
            }
            let created = record.ocr_backfill().map_err(std::io::Error::other)?;
            println!("{}", serde_json::json!({"indexed": created}));
            return Ok(());
        }
        if query == "--system-events" || query == "--watch-system-events" {
            // --system-events [BACKFILL_DAYS]: collect once. --watch-system-events: every minute.
            let days = arguments.next().map(|arg| arg.to_string_lossy().parse::<i64>()).transpose()?.unwrap_or(7);
            loop {
                let report = record.collect_system_events(days).map_err(std::io::Error::other)?;
                println!("{}", serde_json::to_string(&report)?);
                if query == "--system-events" {
                    return Ok(());
                }
                std::thread::sleep(std::time::Duration::from_secs(60));
            }
        }
        if query == "--imap-config" || query == "--imap-consent" || query == "--imap-sync" {
            // --imap-config HOST[:PORT] USER [FOLDER]  |  --imap-consent on|off  |  --imap-sync
            // The password comes from CORTEXOS_IMAP_PASSWORD and is never stored.
            let values: Vec<String> = arguments.map(|arg| arg.to_string_lossy().into_owned()).collect();
            let output = match (query.to_str().unwrap_or_default(), values.as_slice()) {
                ("--imap-config", [host, user]) | ("--imap-config", [host, user, _]) => {
                    record.configure_imap(host, user, values.get(2).map_or("Sent", String::as_str), None).map_err(std::io::Error::other)?;
                    serde_json::json!({"configured": host})
                }
                ("--imap-consent", [state]) if state == "on" || state == "off" => {
                    record.configure_imap("", "", "", Some(state == "on")).map_err(std::io::Error::other)?;
                    serde_json::json!({"consent": state == "on"})
                }
                ("--imap-sync", []) => {
                    let password = std::env::var("CORTEXOS_IMAP_PASSWORD").map_err(|_| "Set CORTEXOS_IMAP_PASSWORD for this run")?;
                    serde_json::to_value(record.imap_sync(&password).map_err(std::io::Error::other)?)?
                }
                _ => return Err("Expected --imap-config HOST USER [FOLDER], --imap-consent on|off or --imap-sync".into()),
            };
            println!("{output}");
            return Ok(());
        }
        if query.to_str().is_some_and(|q| q.starts_with("--link-")) || query == "--watch-link" || query == "--device-name" {
            // Linked devices (one always-on hub, any number of spokes):
            //   hub:   --link-pair NAME | --link-serve [ADDRESS:PORT]
            //   spoke: --link-join CODE HOST[:PORT] | --link-sync | --watch-link [SECONDS]
            //   both:  --link-list | --link-remove ID|NAME | --device-name [NAME]
            let values: Vec<String> = arguments.map(|arg| arg.to_string_lossy().into_owned()).collect();
            let output = match (query.to_str().unwrap_or_default(), values.as_slice()) {
                ("--device-name", []) => serde_json::json!({"device": cortexos::link::device_name(&record).map_err(std::io::Error::other)?}),
                ("--device-name", [name]) => {
                    record.set_device_name(name).map_err(std::io::Error::other)?;
                    serde_json::json!({"device": name})
                }
                ("--link-pair", [name]) => {
                    let code = record.link_pair(name).map_err(std::io::Error::other)?;
                    serde_json::json!({"code": code, "next": format!(
                        "On {name}, run: cortexos --default-record --link-join {code} <this device's address>. Keep the code private; it works until you run --link-remove {name}.")})
                }
                ("--link-join", [code, address]) => {
                    let id = record.link_join(code, address).map_err(std::io::Error::other)?;
                    let report = record.link_sync().map_err(std::io::Error::other)?;
                    serde_json::json!({"link": id, "first_sync": report.into_iter().map(|r| r.map_or_else(|e| serde_json::json!({"error": e}), |r| serde_json::to_value(r).unwrap_or_default())).collect::<Vec<_>>()})
                }
                ("--link-list", []) => serde_json::to_value(record.link_list().map_err(std::io::Error::other)?)?,
                ("--link-remove", [id]) => serde_json::json!({"removed": record.link_remove(id).map_err(std::io::Error::other)?}),
                ("--link-sync", []) => serde_json::to_value(
                    record.link_sync().map_err(std::io::Error::other)?.into_iter()
                        .map(|r| r.map_or_else(|e| serde_json::json!({"error": e}), |r| serde_json::to_value(r).unwrap_or_default()))
                        .collect::<Vec<_>>(),
                )?,
                ("--link-serve", [] | [_]) => {
                    let address = values.first().cloned().unwrap_or_else(|| format!("0.0.0.0:{}", cortexos::link::DEFAULT_PORT));
                    let listener = std::net::TcpListener::bind(&address)?;
                    println!("Serving linked devices on {address} as {}", cortexos::link::device_name(&record).map_err(std::io::Error::other)?);
                    let stop = std::sync::atomic::AtomicBool::new(false);
                    record.link_serve(listener, &stop).map_err(std::io::Error::other)?;
                    return Ok(());
                }
                ("--watch-link", [] | [_]) => {
                    let seconds = values.first().map(|v| v.parse::<u64>()).transpose()?.unwrap_or(60).clamp(10, 3600);
                    println!("Syncing with the hub every {seconds} seconds");
                    loop {
                        // An unreachable hub is normal (laptop away from home): the record keeps
                        // everything and the next pass catches up.
                        for result in record.link_sync().map_err(std::io::Error::other)? {
                            match result {
                                Ok(report) if report.pushed_entries + report.pulled_entries + report.pushed_deletions + report.pulled_deletions > 0 => {
                                    println!("{}", serde_json::to_string(&report)?)
                                }
                                Ok(_) => {}
                                Err(error) => eprintln!("Hub not reachable: {error}"),
                            }
                        }
                        std::thread::sleep(std::time::Duration::from_secs(seconds));
                    }
                }
                _ => return Err("Expected --link-pair NAME, --link-serve [ADDRESS:PORT], --link-join CODE HOST[:PORT], --link-sync, --watch-link [SECONDS], --link-list, --link-remove ID|NAME or --device-name [NAME]".into()),
            };
            println!("{output}");
            return Ok(());
        }
        if query.to_str().is_some_and(|q| q.starts_with("--google-")) || query == "--watch-google" {
            // --google-config CLIENT_ID (secret in CORTEXOS_GOOGLE_CLIENT_SECRET) | --google-consent on|off
            // | --google-connect | --google-disconnect | --google-sync [MINUTES] | --google-status
            // | --watch-google [MINUTES]
            use cortexos::google::Endpoints;
            let endpoints = Endpoints::default();
            let values: Vec<String> = arguments.map(|arg| arg.to_string_lossy().into_owned()).collect();
            let minutes = |default: i64| -> Result<i64, Box<dyn Error>> {
                Ok(values.first().map(|v| v.parse::<i64>()).transpose()?.unwrap_or(default).clamp(1, 7 * 24 * 60))
            };
            let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default();
            let output = match (query.to_str().unwrap_or_default(), values.as_slice()) {
                ("--google-config", [client_id]) => {
                    let secret = std::env::var("CORTEXOS_GOOGLE_CLIENT_SECRET").map_err(|_| "Set CORTEXOS_GOOGLE_CLIENT_SECRET for this run")?;
                    record.google_configure(client_id, &secret).map_err(std::io::Error::other)?;
                    serde_json::json!({"configured": true})
                }
                ("--google-consent", [state]) if state == "on" || state == "off" => {
                    record.set_google_consent(state == "on").map_err(std::io::Error::other)?;
                    serde_json::json!({"consent": state == "on", "scope": "drive.readonly",
                        "reads": "the text of Google Docs, Sheets and Slides you had open, and nothing else"})
                }
                ("--google-connect", []) => {
                    record.google_connect(&endpoints, |url| {
                        eprintln!("Opening Google sign-in. If no browser opens, visit:
{url}");
                        open_in_browser(url);
                    }).map_err(std::io::Error::other)?;
                    serde_json::json!({"connected": true})
                }
                ("--google-disconnect", []) => {
                    record.google_disconnect(&endpoints).map_err(std::io::Error::other)?;
                    serde_json::json!({"connected": false})
                }
                ("--google-status", []) => serde_json::to_value(record.google_status().map_err(std::io::Error::other)?)?,
                ("--google-sync", [] | [_]) => {
                    let since = now() - minutes(60)? * 60;
                    serde_json::to_value(record.google_sync(&endpoints, since).map_err(std::io::Error::other)?)?
                }
                ("--watch-google", [] | [_]) => {
                    let interval = minutes(5)?;
                    if !record.google_status().map_err(std::io::Error::other)?.connected {
                        return Err("Google is not connected. Run --google-consent on, then --google-connect.".into());
                    }
                    println!("Watching Google documents every {interval} minutes");
                    loop {
                        // Look back two intervals, so a document open across a boundary is caught.
                        match record.google_sync(&endpoints, now() - 2 * interval * 60) {
                            Ok(report) if report.fetched > 0 || !report.failed.is_empty() => println!("{}", serde_json::to_string(&report)?),
                            Ok(_) => {}
                            Err(error) => eprintln!("Google sync failed: {error}"),
                        }
                        std::thread::sleep(std::time::Duration::from_secs(interval as u64 * 60));
                    }
                }
                _ => return Err("Expected --google-config CLIENT_ID, --google-consent on|off, --google-connect, --google-disconnect, --google-sync [MINUTES], --google-status or --watch-google [MINUTES]".into()),
            };
            println!("{output}");
            return Ok(());
        }
        if query == "--import-notifications" {
            // --import-notifications [DATABASE]: Windows toasts (app and title only, T2).
            let database = arguments.next().map(PathBuf::from);
            let report = record.import_notifications(database.as_deref()).map_err(std::io::Error::other)?;
            println!("{}", serde_json::to_string(&report)?);
            return Ok(());
        }
        if query == "--import-email" || query == "--import-calendar" || query == "--import-voice-memos" {
            // --import-email [--me ADDRESS]... PATH...   --import-calendar PATH...   --import-voice-memos PATH...
            let mut me = Vec::new();
            let mut paths = Vec::new();
            let mut rest = arguments.map(|arg| arg.to_string_lossy().into_owned());
            while let Some(argument) = rest.next() {
                if argument == "--me" {
                    me.push(rest.next().ok_or("Expected an address after --me")?);
                } else {
                    paths.push(PathBuf::from(argument));
                }
            }
            if paths.is_empty() {
                return Err("Expected one or more files or folders".into());
            }
            let report = match query.to_str() {
                Some("--import-email") => record.import_email(&paths, &me),
                Some("--import-calendar") => record.import_calendar(&paths),
                _ => record.import_voice_memos(&paths),
            }
            .map_err(std::io::Error::other)?;
            println!("{}", serde_json::to_string(&report)?);
            return Ok(());
        }
        if query == "--tag-nodes" {
            let limit = arguments.next().and_then(|a| a.to_str().and_then(|t| t.parse().ok())).unwrap_or(100_000);
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
            let model = cortexos::node_tags::model();
            let pass = record.tag_nodes(model.as_deref(), limit, now, &mut || None, &|done, total| eprintln!("tagged {done} / {total}")).map_err(std::io::Error::other)?;
            println!("{}", serde_json::to_string(&pass)?);
            return Ok(());
        }
        if query == "--nodes" {
            let words = arguments.map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ");
            for n in record.nodes(&words, 40).map_err(std::io::Error::other)? {
                println!("#{} [{}] {} | {}", n.id, n.topic, n.summary, n.tags);
            }
            return Ok(());
        }
        if query == "--import-documents" {
            let paths: Vec<PathBuf> = arguments.map(PathBuf::from).collect();
            if paths.is_empty() {
                return Err("Expected one or more files or folders".into());
            }
            println!("{}", serde_json::to_string(&record.import_documents(&paths).map_err(std::io::Error::other)?)?);
            return Ok(());
        }
        if query == "--files" {
            // --files [QUERY [OFFSET]]: documents with previews and provenance, newest import first.
            let search = arguments.next().map(|arg| arg.to_string_lossy().into_owned()).unwrap_or_default();
            let offset = arguments.next().map(|arg| arg.to_string_lossy().parse::<i64>()).transpose()?.unwrap_or(0);
            println!("{}", serde_json::to_string(&record.documents(&search, offset).map_err(std::io::Error::other)?)?);
            return Ok(());
        }
        if query == "--learn" {
            // JSON request on stdin: {action: sets} | {action: cards, set} | {action: grade, entry_id, grade}
            if arguments.next().is_some() {
                return Err("Expected the learn request as JSON on stdin".into());
            }
            let request = serde_json::from_reader(std::io::stdin().lock())?;
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
            println!("{}", record.learn_action(request, now).map_err(std::io::Error::other)?);
            return Ok(());
        }
        if query == "--lab" {
            // JSON request on stdin: {action: list|save|open|delete, space_id, ...}
            if arguments.next().is_some() {
                return Err("Expected the lab request as JSON on stdin".into());
            }
            let request = serde_json::from_reader(std::io::stdin().lock())?;
            println!("{}", record.lab_action(request).map_err(std::io::Error::other)?);
            return Ok(());
        }
        if query == "--nudges" {
            // --nudges: unseen nudges for the desktop. --nudge-seen ID marks one seen.
            println!("{}", cortexos::triggers::nudges_json(&record.nudges(false, 5)?));
            return Ok(());
        }
        if query == "--nudge-seen" {
            let id: i64 = arguments.next().and_then(|arg| arg.into_string().ok()).ok_or("Expected a nudge id")?.parse()?;
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
            println!("{}", serde_json::json!({"seen": record.nudge_seen(id, now)?}));
            return Ok(());
        }
        if query == "--resume" {
            // --resume [MIN_BREAK_SECONDS]: where the user left off before their latest break.
            let min_break = arguments
                .next()
                .and_then(|arg| arg.into_string().ok())
                .map(|text| text.parse::<i64>())
                .transpose()?
                .unwrap_or(1200)
                .clamp(300, 86_400);
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
            println!("{}", record.resume(now, min_break)?.unwrap_or(serde_json::Value::Null));
            return Ok(());
        }
        if query == "--you" {
            // --you FROM TO: recurring themes, first-raised dates and idea connections, from the
            // author's own words. Deterministic; no model calls.
            let mut bounds = arguments.map(|arg| arg.to_string_lossy().parse::<i64>());
            let (Some(Ok(from)), Some(Ok(to)), None) = (bounds.next(), bounds.next(), bounds.next()) else {
                return Err("Expected --you FROM TO in unix seconds".into());
            };
            let mut report = serde_json::to_value(record.you(from, to).map_err(std::io::Error::other)?)?;
            // Routine and app time sit beside the ideas: habits over the last four weeks (all
            // linked devices), app time for the period shown.
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
            report["habits"] = serde_json::to_value(record.habits(now, 28, cortexos::habits::local_utc_offset_minutes())?)?;
            report["apps"] = serde_json::to_value(record.app_usage(from, to.min(now), 8)?)?;
            report["games"] = serde_json::to_value(record.game_sessions(from, to.min(now))?)?;
            println!("{report}");
            return Ok(());
        }
        if query == "--ots-consent" || query == "--ots-stamp" || query == "--ots-upgrade"
            || query == "--ots-status" || query == "--ots-export"
        {
            // OpenTimestamps. Only --ots-stamp and --ots-upgrade go online, and only with consent on.
            let argument = arguments.next().map(|arg| arg.to_string_lossy().into_owned());
            let extra = arguments.next().map(PathBuf::from);
            let output = match (query.to_str().unwrap_or_default(), argument.as_deref()) {
                ("--ots-consent", Some(state @ ("on" | "off"))) => {
                    record.set_ots_consent(state == "on").map_err(std::io::Error::other)?;
                    serde_json::json!({"consent": state == "on", "sends": "one 32-byte checkpoint hash per stamp",
                                       "calendars": cortexos::opentimestamps::DEFAULT_CALENDARS})
                }
                ("--ots-consent", None) => serde_json::json!({"consent": record.ots_consent().map_err(std::io::Error::other)?}),
                ("--ots-stamp", None) => serde_json::to_value(record.ots_stamp().map_err(std::io::Error::other)?)?,
                ("--ots-upgrade", Some(id)) => serde_json::to_value(record.ots_upgrade(id.parse()?).map_err(std::io::Error::other)?)?,
                ("--ots-status", Some(id)) => serde_json::to_value(record.ots_status(id.parse()?).map_err(std::io::Error::other)?)?,
                ("--ots-export", Some(id)) => {
                    let target = extra.ok_or("Expected an output .ots path")?;
                    std::fs::write(&target, record.ots_proof(id.parse()?).map_err(std::io::Error::other)?)?;
                    serde_json::json!({"written": target})
                }
                _ => return Err("Expected --ots-consent on|off, --ots-stamp, --ots-upgrade ID, --ots-status ID or --ots-export ID FILE".into()),
            };
            println!("{output}");
            return Ok(());
        }
        if query == "--blur-region" {
            // --blur-region list | add TITLE X Y W H | remove ID   (X, Y, W, H as window fractions)
            let parts: Vec<String> = arguments.map(|arg| arg.to_string_lossy().into_owned()).collect();
            let output = match parts.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
                ["list"] => serde_json::to_value(record.blur_regions().map_err(std::io::Error::other)?)?,
                ["candidates"] => serde_json::to_value(record.blur_candidates().map_err(std::io::Error::other)?)?,
                ["export", id, target] => {
                    record.export_screenshot(id.parse()?, std::path::Path::new(target)).map_err(std::io::Error::other)?;
                    serde_json::json!({"written": target})
                }
                ["add", title, x, y, w, h] => serde_json::json!({"id": record
                    .add_blur_region(title, x.parse()?, y.parse()?, w.parse()?, h.parse()?)
                    .map_err(std::io::Error::other)?}),
                ["remove", id] => serde_json::json!({"removed": record.remove_blur_region(id.parse()?).map_err(std::io::Error::other)?}),
                _ => return Err("Expected list, candidates, export ID FILE, add TITLE X Y W H, or remove ID".into()),
            };
            println!("{output}");
            return Ok(());
        }
        if query == "--import-ai-chats" {
            // --import-ai-chats claude-code|codex|antigravity [ROOT]: sessions as T1, tool calls as T2.
            let agent = arguments
                .next()
                .and_then(|arg| arg.into_string().ok())
                .and_then(|name| cortexos::ai_chats::Agent::parse(&name))
                .ok_or("Expected claude-code, codex or antigravity")?;
            let root = arguments.next().map(PathBuf::from);
            if arguments.next().is_some() {
                return Err("Unexpected AI chat import argument".into());
            }
            let report = record.import_ai_chats(agent, root.as_deref()).map_err(std::io::Error::other)?;
            println!("{}", serde_json::to_string(&report)?);
            return Ok(());
        }
        if query == "--file-entries" {
            // User filing from the desktop (drag onto a folder): same write as MCP file_entries.
            let mut ids = arguments.map(|arg| {
                arg.into_string().map_err(|_| "Expected UTF-8").and_then(|text| {
                    text.parse::<i64>().ok().filter(|id| *id > 0).ok_or("Expected positive IDs")
                })
            });
            let folder = ids.next().ok_or("Expected a folder ID")??;
            let entries = ids.collect::<Result<Vec<_>, _>>()?;
            if !(1..=500).contains(&entries.len()) {
                return Err("Expected 1 to 500 entry IDs".into());
            }
            let filed = record.file_entries(folder, &entries)?;
            println!("{}", serde_json::json!({"filed": filed, "folder_id": folder}));
            return Ok(());
        }
        if query == "--promote-rung" {
            let parts = arguments.map(|arg| arg.into_string().ok()
                .and_then(|value| value.parse::<i64>().ok()).ok_or("Expected rung start and project"))
                .collect::<Result<Vec<_>, _>>()?;
            let [start, project] = parts.as_slice() else { return Err("Expected rung start and project".into()); };
            println!("{}", serde_json::json!({"ids": record.promote_rung(*start, (*project != 0).then_some(*project))?}));
            return Ok(());
        }
        if query == "--day-summary" {
            let bounds = arguments.map(|arg| arg.into_string().ok()
                .and_then(|value| value.parse::<i64>().ok()).ok_or("Expected integer day bounds"))
                .collect::<Result<Vec<_>, _>>()?;
            let [start, end] = bounds.as_slice() else {
                return Err("Expected two day bounds".into());
            };
            println!("{}", record.day_summary(*start, *end)?);
            return Ok(());
        }
        if query == "--projects-overview" {
            if arguments.next().is_some() {
                return Err("Unexpected Projects argument".into());
            }
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
            println!("{}", record.projects_overview(now)?);
            return Ok(());
        }
        if query == "--browser-searches" {
            let before = arguments.next().and_then(|arg| arg.into_string().ok())
                .ok_or("Expected an exclusive end time")?.parse()?;
            let page = arguments.next().and_then(|arg| arg.into_string().ok())
                .ok_or("Expected a page number")?.parse()?;
            if arguments.next().is_some() {
                return Err("Unexpected Searches argument".into());
            }
            println!("{}", record.browser_searches(before, page)?);
            return Ok(());
        }
        if query == "--waves" {
            let days = arguments.next().and_then(|arg| arg.into_string().ok())
                .ok_or("Expected number of days")?.parse()?;
            if arguments.next().is_some() {
                return Err("Unexpected Waves argument".into());
            }
            let today = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() / 86400) as i64;
            println!("{}", record.waves(today, days)?);
            return Ok(());
        }
        if matches!(query.to_str().unwrap_or_default(), "--cortex-studio" | "--cortex-run" | "--cortex-lens" | "--cortex-forget" | "--cortex-decide" | "--cortex-night" | "--cortex-heat") {
            // The desktop's Cortex Studio: one snapshot, one run's task graph, an entry's lens, forget, approve/revert.
            use cortexos::cortex::{models::Config, studio};
            let number = |arguments: &mut dyn Iterator<Item = std::ffi::OsString>| -> Result<i64, Box<dyn std::error::Error>> { Ok(arguments.next().and_then(|a| a.into_string().ok()).ok_or("Expected a number")?.parse()?) };
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
            let value = match query.to_str().unwrap_or_default() {
                "--cortex-studio" => studio::snapshot(&record, &Config::load()?, now, number(&mut arguments)?),
                "--cortex-run" => studio::run(&record, number(&mut arguments)?),
                "--cortex-lens" => studio::lens(&record, number(&mut arguments)?)?,
                "--cortex-forget" => serde_json::json!({"forgotten": studio::forget(&record, number(&mut arguments)?)?}),
                "--cortex-heat" => studio::memory_heat(&record, &Config::load()?, &arguments.next().and_then(|a| a.into_string().ok()).unwrap_or_default(), now),
                "--cortex-night" => {
                    let verb = arguments.next().and_then(|a| a.into_string().ok()).ok_or("Expected keep or discard")?;
                    let n = number(&mut arguments)? as usize;
                    serde_json::json!({"result": cortexos::night::decide(n, verb == "keep")?})
                }
                _ => {
                    let id = number(&mut arguments)?;
                    let action = arguments.next().and_then(|a| a.into_string().ok()).ok_or("Expected approve or revert")?;
                    serde_json::json!({"status": studio::decide(&record, id, &action)?})
                }
            };
            println!("{value}");
            return Ok(());
        }
        if query == "--cortex-panel" {
            // `--cortex-panel DAYS [--set-model ID on|off | --set-mode MODE | --set-budget N|off]`: the cortex-cli
            // panel in the app. Applies the one change asked for, then prints usage and settings.
            use cortexos::cortex::models::Config;
            let days: i64 = arguments.next().and_then(|a| a.into_string().ok()).ok_or("Expected a number of days")?.parse()?;
            let mut config = Config::load()?;
            match arguments.next().and_then(|a| a.into_string().ok()).as_deref() {
                Some("--set-model") => {
                    let id = arguments.next().and_then(|a| a.into_string().ok()).ok_or("Expected a model id")?;
                    let on = arguments.next().and_then(|a| a.into_string().ok()).as_deref() == Some("on");
                    config.models.iter_mut().find(|m| m.id == id).ok_or("No such model")?.enabled = on;
                    config.save()?;
                }
                Some("--set-mode") => {
                    let mode = arguments.next().and_then(|a| a.into_string().ok()).ok_or("Expected a mode")?;
                    if !matches!(mode.as_str(), "eco" | "balanced" | "max") { return Err("Mode is eco, balanced or max".into()); }
                    config.mode = mode;
                    config.save()?;
                }
                Some("--set-budget") => {
                    let value = arguments.next().and_then(|a| a.into_string().ok()).ok_or("Expected a budget")?;
                    config.budget_usd_day = if value == "off" { None } else { Some(value.parse()?) };
                    config.save()?;
                }
                _ => {}
            }
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
            println!("{}", serde_json::json!({
                "settings": {"mode": config.mode, "budget_usd_day": config.budget_usd_day, "bias": config.bias, "allow_api_keys": config.allow_api_keys, "models": config.models},
                "usage": record.cortex_usage(now - days.clamp(1, 365) * 86_400, 12)?,
            }));
            return Ok(());
        }
        if query == "--numbers" {
            // `--numbers` alone: all time. `--numbers FROM TO`: entries in [FROM, TO), unix seconds.
            let period = (arguments.next(), arguments.next());
            if arguments.next().is_some() {
                return Err("Unexpected Numbers argument".into());
            }
            let report = match period {
                (None, None) => {
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
                    record.numbers(now)?
                }
                (Some(from), Some(to)) => record.numbers_between(
                    from.to_string_lossy().parse()?,
                    to.to_string_lossy().parse()?,
                )?,
                _ => return Err("Numbers takes no period or both FROM and TO".into()),
            };
            println!("{}", serde_json::to_string(&report)?);
            return Ok(());
        }
        if query == "--omnibox" {
            if arguments.next().is_some() {
                return Err("Expected search arguments as JSON on stdin".into());
            }
            let request = serde_json::from_reader(std::io::stdin().lock())?;
            let result = record.omnibox(request).map_err(std::io::Error::other)?;
            println!("{}", serde_json::to_string(&result)?);
            return Ok(());
        }
        if query == "--table" {
            if arguments.next().is_some() {
                return Err("Expected table arguments as JSON on stdin".into());
            }
            let request = serde_json::from_reader(std::io::stdin().lock())?;
            let result = record.table_action(request).map_err(std::io::Error::other)?;
            println!("{}", serde_json::to_string(&result)?);
            return Ok(());
        }
        if query == "--space" {
            if arguments.next().is_some() {
                return Err("Expected space arguments as JSON on stdin".into());
            }
            let request = serde_json::from_reader(std::io::stdin().lock())?;
            let result = record.space_action(request).map_err(std::io::Error::other)?;
            println!("{}", serde_json::to_string(&result)?);
            return Ok(());
        }
        if query == "--set-view" {
            if arguments.next().is_some() {
                return Err("Expected a view patch as JSON on stdin".into());
            }
            let patch = serde_json::from_reader(std::io::stdin().lock())?;
            let result = record.set_view(patch).map_err(std::io::Error::other)?;
            println!("{}", serde_json::to_string(&result)?);
            return Ok(());
        }
        if query == "--hosted-preview" || query == "--hosted-send" {
            let approval = if query == "--hosted-send" {
                Some(arguments.next().and_then(|arg| arg.into_string().ok())
                    .ok_or("Expected the reviewed approval digest")?)
            } else {
                None
            };
            if arguments.next().is_some() {
                return Err("Unexpected hosted request argument".into());
            }
            let request = serde_json::from_reader(std::io::stdin().lock())?;
            let result = match approval {
                Some(approval) => record.hosted_send(request, &approval),
                None => record.hosted_preview(request),
            }.map_err(std::io::Error::other)?;
            println!("{}", serde_json::to_string(&result)?);
            return Ok(());
        }
        if query == "--tag-run" {
            if arguments.next().is_some() {
                return Err("Expected tag-run arguments as JSON on stdin".into());
            }
            let input = serde_json::from_reader(std::io::stdin().lock())?;
            let result = record.tag_run_action(input).map_err(std::io::Error::other)?;
            println!("{}", serde_json::to_string(&result)?);
            return Ok(());
        }
        if query == "--mcp" {
            // --mcp lean: three tools (context, read_entry, call) instead of every one.
            let lean = match arguments.next().map(|arg| arg.into_string()) {
                None => false,
                Some(Ok(mode)) if mode == "lean" => true,
                _ => return Err("Unexpected MCP argument".into()),
            };
            if arguments.next().is_some() {
                return Err("Unexpected MCP argument".into());
            }
            cortexos::mcp::serve_mode(&record, lean, std::io::stdin().lock(), std::io::stdout().lock())?;
            return Ok(());
        }
        if query == "--import-shell-history" {
            use cortexos::linux_capture::{HistoryFormat, ShellHistory};
            use cortexos::shell_history::TextHistory;
            use cortexos::source::Source;

            let format = match arguments
                .next()
                .as_deref()
                .and_then(std::ffi::OsStr::to_str)
            {
                Some("bash") => HistoryFormat::Text(TextHistory::Bash),
                Some("zsh") => HistoryFormat::Text(TextHistory::Zsh),
                Some("fish") => HistoryFormat::Text(TextHistory::Fish),
                Some("powershell") => HistoryFormat::Text(TextHistory::PowerShell),
                Some("atuin") => HistoryFormat::Atuin,
                _ => return Err("Expected bash, zsh, fish, powershell, or atuin".into()),
            };
            let history = arguments
                .next()
                .map(PathBuf::from)
                .ok_or("Expected a history path")?;
            if arguments.next().is_some() {
                return Err("Unexpected argument after history path".into());
            }
            let mut source = ShellHistory::new(history, format);
            source.enable().map_err(std::io::Error::other)?;
            println!(
                "Imported {} shell commands",
                source.backfill(&record).map_err(std::io::Error::other)?
            );
            return Ok(());
        }
        if query == "--import-git" {
            use cortexos::{git_capture::GitSource, source::Source};
            let root = arguments
                .next()
                .map(PathBuf::from)
                .ok_or("Expected a Git repository path")?;
            if arguments.next().is_some() {
                return Err("Unexpected argument after repository path".into());
            }
            let mut source = GitSource::new(root);
            source.enable().map_err(std::io::Error::other)?;
            println!(
                "Imported {} Git commits",
                source.backfill(&record).map_err(std::io::Error::other)?
            );
            return Ok(());
        }
        if query == "--watch-files" {
            use cortexos::{file_capture::FileSource, source::Source};
            let root = arguments
                .next()
                .map(PathBuf::from)
                .ok_or("Expected a file watch root")?;
            if arguments.next().is_some() {
                return Err("Unexpected argument after watch root".into());
            }
            let mut source = FileSource::new(root);
            source.enable().map_err(std::io::Error::other)?;
            println!("Watching files");
            loop {
                let count = source.live(&record).map_err(std::io::Error::other)?;
                if count > 0 {
                    println!("Captured {count} file events");
                }
            }
        }
        if query == "--capture-shell" {
            use std::io::Read;
            let mut metadata = arguments.map(|arg| {
                arg.into_string()
                    .map_err(|_| "Shell metadata must be UTF-8")
            });
            let status = metadata.next().ok_or("Expected exit code")??.parse()?;
            let cwd = metadata.next().ok_or("Expected cwd")??;
            let start = metadata.next().ok_or("Expected start time")??;
            let end = metadata.next().ok_or("Expected end time")??;
            if metadata.next().is_some() {
                return Err("Unexpected shell metadata".into());
            }
            let mut command = String::new();
            std::io::stdin()
                .take(1_048_577)
                .read_to_string(&mut command)?;
            if command.len() > 1_048_576 {
                return Err("Shell command exceeds the capture limit".into());
            }
            cortexos::linux_capture::capture_command(
                &record, &command, &cwd, status, &start, &end,
            )
            .map_err(std::io::Error::other)?;
            // A failed command: one line on how the same failure was fixed before. The shell hook
            // shows whatever this prints; CORTEXOS_HINTS=0 turns it off.
            if status != 0 && std::env::var("CORTEXOS_HINTS").as_deref() != Ok("0") {
                let before = start.split('.').next().and_then(|secs| secs.parse::<i64>().ok()).unwrap_or(i64::MAX);
                if let Ok(Some(fix)) = record.past_fix(&command, Some(&cwd), before) {
                    println!("{}", cortexos::fixes::hint_line(&fix));
                }
            }
            return Ok(());
        }
        if query == "--import-browser" {
            use cortexos::{
                browser_capture::{BrowserFormat, BrowserSource},
                source::Source,
            };
            let format = match arguments
                .next()
                .as_deref()
                .and_then(std::ffi::OsStr::to_str)
            {
                Some("firefox") => BrowserFormat::Firefox,
                Some("chromium" | "brave" | "edge" | "chrome") => BrowserFormat::Chromium,
                Some("safari") => BrowserFormat::Safari,
                _ => return Err("Expected firefox, chromium, brave, edge, chrome, or safari".into()),
            };
            let history = arguments
                .next()
                .map(PathBuf::from)
                .ok_or("Expected a browser history database path")?;
            if arguments.next().is_some() {
                return Err("Unexpected argument after history path".into());
            }
            let mut source = BrowserSource::new(history, format);
            source.enable().map_err(std::io::Error::other)?;
            println!(
                "Imported {} browser visits",
                source.backfill(&record).map_err(std::io::Error::other)?
            );
            return Ok(());
        }
        if query == "--browser-native-host" {
            cortexos::browser_capture::native_host(
                &record,
                std::io::stdin().lock(),
                std::io::stdout().lock(),
            )
            .map_err(std::io::Error::other)?;
            return Ok(());
        }
        if query == "--project-domains" {
            let mut arguments =
                arguments.map(|arg| arg.into_string().map_err(|_| "Expected UTF-8"));
            let name = arguments.next().ok_or("Expected a project name")??;
            let replacement = match arguments.next().transpose()? {
                None => None,
                Some(flag) if flag == "--set" => Some(arguments.collect::<Result<Vec<_>, _>>()?),
                Some(_) => return Err("Expected --set before replacement domains".into()),
            };
            let domains = cortexos::browser_capture::project_domains(
                &record,
                &name,
                replacement.as_deref(),
            )
            .map_err(std::io::Error::other)?;
            println!("{}", serde_json::to_string(&domains)?);
            return Ok(());
        }
        if query == "--ribbon-and-spine" || query == "--day-ribbon" || query == "--spine-rungs" || query == "--day-digests" {
            let mut bounds = arguments.map(|arg| arg.into_string().map_err(|_| "Expected UTF-8"));
            let start = bounds
                .next()
                .ok_or("Expected the day start in Unix seconds")??
                .parse()?;
            let end = bounds
                .next()
                .ok_or("Expected the day end in Unix seconds")??
                .parse()?;
            if bounds.next().is_some() {
                return Err("Unexpected ribbon argument".into());
            }
            let output = if query == "--ribbon-and-spine" {
                serde_json::json!({"hours": record.day_ribbon(start, end)?, "rungs": record.spine_rungs(start, end)?}).to_string()
            } else if query == "--spine-rungs" {
                serde_json::to_string(&record.spine_rungs(start, end)?)?
            } else if query == "--day-digests" {
                serde_json::to_string(&record.day_digests(start, end)?)?
            } else {
                serde_json::to_string(&record.day_ribbon(start, end)?)?
            };
            println!("{output}");
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        if query == "--watch-x11-focus" {
            use cortexos::{source::Source, x11_capture::X11Focus};
            let mut source = X11Focus::default();
            for flag in arguments {
                if flag == "--clipboard" {
                    source = source.with_clipboard();
                } else if flag == "--screenshots" {
                    source = source.with_screenshots();
                } else {
                    return Err("Expected optional --clipboard or --screenshots".into());
                }
            }
            source.enable().map_err(std::io::Error::other)?;
            println!("Watching X11 focus");
            loop {
                let count = source.live(&record).map_err(std::io::Error::other)?;
                if count > 0 {
                    println!("Captured {count} moments");
                }
            }
        }
        #[cfg(target_os = "windows")]
        if query == "--watch-windows-focus" {
            use cortexos::{source::Source, windows_capture::WindowsFocus};
            let mut source = WindowsFocus::default();
            for flag in arguments {
                if flag == "--clipboard" {
                    source = source.with_clipboard();
                } else if flag == "--screenshots" {
                    source = source.with_screenshots();
                } else {
                    return Err("Expected optional --clipboard or --screenshots".into());
                }
            }
            source.enable().map_err(std::io::Error::other)?;
            println!("Watching Windows focus");
            loop {
                let count = source.live(&record).map_err(std::io::Error::other)?;
                if count > 0 {
                    println!("Captured {count} moments");
                }
            }
        }
        if query == "--moment-at" {
            let timestamp = arguments
                .next()
                .and_then(|arg| arg.into_string().ok())
                .ok_or("Expected a timestamp in Unix seconds")?
                .parse()?;
            if arguments.next().is_some() {
                return Err("Unexpected moment argument".into());
            }
            println!("{}", serde_json::to_string(&record.moment_at(timestamp)?)?);
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        if query == "--watch-wayland-focus" {
            use cortexos::{source::Source, wayland_capture::WaylandFocus};
            let mut source = WaylandFocus::default();
            if let Some(flag) = arguments.next() {
                if flag != "--clipboard" || arguments.next().is_some() {
                    return Err("Expected optional --clipboard".into());
                }
                source = source.with_clipboard();
            }
            source.enable().map_err(std::io::Error::other)?;
            println!("Watching Wayland focus");
            loop {
                let count = source.live(&record).map_err(std::io::Error::other)?;
                if count > 0 {
                    println!("Captured {count} moments");
                }
            }
        }
        #[cfg(target_os = "linux")]
        if query == "--capture-portal-screenshot" {
            if arguments.next().is_some() {
                return Err("Unexpected portal screenshot argument".into());
            }
            match cortexos::screenshot_capture::portal_capture(&record)
                .map_err(std::io::Error::other)?
            {
                Some(id) => println!("Captured screenshot {id}"),
                None => println!("Screenshot skipped"),
            }
            return Ok(());
        }
        #[cfg(target_os = "linux")]
        if query == "--watch-compositor-focus" {
            use cortexos::{compositor_capture::CompositorFocus, source::Source};
            if arguments.next().is_some() {
                return Err("Unexpected compositor focus argument".into());
            }
            let mut source = CompositorFocus::default();
            source.enable().map_err(std::io::Error::other)?;
            println!("Waiting for KDE or GNOME focus updates");
            loop {
                let count = source.live(&record).map_err(std::io::Error::other)?;
                if count > 0 {
                    println!("Captured {count} moments");
                }
            }
        }
        if query == "--promote" || query == "--promote-moment" || query == "--retention-preview" {
            let values = arguments
                .map(|arg| arg.into_string().map_err(|_| "Expected UTF-8"))
                .collect::<Result<Vec<_>, _>>()?;
            let output = match (query.to_str(), values.as_slice()) {
                (Some("--promote"), [id]) => serde_json::json!({
                    "promoted": record.promote_entry(id.parse()?)?
                }),
                (Some("--promote-moment"), [time]) => serde_json::json!({
                    "entry_id": record.promote_moment(time.parse()?)?
                }),
                (Some("--retention-preview"), [time, activity, ambient]) =>
                    serde_json::to_value(record.retention_preview(time.parse()?, activity.parse()?, ambient.parse()?)?)?,
                _ => return Err("Expected --promote <id> or --retention-preview <unix-time> <activity-days> <ambient-days>".into()),
            };
            println!("{output}");
            return Ok(());
        }
        if query == "--daily-maintenance" {
            let values = arguments
                .map(|arg| arg.into_string().map_err(|_| "Expected UTF-8"))
                .collect::<Result<Vec<_>, _>>()?;
            let [start, end, now] = values.as_slice() else {
                return Err(
                    "Expected --daily-maintenance <yesterday-start> <today-start> <now>".into(),
                );
            };
            let report = record.daily_maintenance(start.parse()?, end.parse()?, now.parse()?)?;
            println!("{}", serde_json::to_string(&report)?);
            return Ok(());
        }
        if query == "--private" {
            // --private MINUTES: pause all capture, here and on linked devices, then resume by itself.
            let minutes = arguments
                .next()
                .and_then(|arg| arg.into_string().ok())
                .ok_or("Expected --private MINUTES")?
                .parse::<i64>()?;
            if !(1..=1440).contains(&minutes) {
                return Err("Private mode lasts 1 to 1440 minutes".into());
            }
            record.pause_capture_for(minutes)?;
            println!("{}", serde_json::to_string(&record.capture_status()?)?);
            return Ok(());
        }
        if query == "--capture-status" || query == "--capture-pause" || query == "--capture-resume"
        {
            let source = arguments
                .next()
                .map(|arg| arg.into_string().map_err(|_| "Expected UTF-8"))
                .transpose()?;
            if arguments.next().is_some() || (query == "--capture-status" && source.is_some()) {
                return Err("Unexpected capture-control argument".into());
            }
            if query != "--capture-status" {
                let pause = query == "--capture-pause";
                match source {
                    Some(id) => record.set_source_paused(&id, pause)?,
                    None => record.set_capture_paused(pause)?,
                }
            }
            println!("{}", serde_json::to_string(&record.capture_status()?)?);
            return Ok(());
        }
        if query == "--capture-domain" {
            let values = arguments
                .map(|value| value.into_string().map_err(|_| "Expected UTF-8"))
                .collect::<Result<Vec<_>, _>>()?;
            let [domain, mode] = values.as_slice() else {
                return Err(
                    "Expected --capture-domain <hostname> <allow|exclude|metadata|default>".into(),
                );
            };
            cortexos::browser_capture::set_domain_policy(&record, domain, mode)
                .map_err(std::io::Error::other)?;
            return Ok(());
        }
        if query == "--discard-capture-window" {
            let minutes = arguments
                .next()
                .and_then(|arg| arg.into_string().ok())
                .ok_or("Expected the number of minutes")?
                .parse()?;
            if arguments.next().is_some() {
                return Err("Unexpected panic-window argument".into());
            }
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs() as i64;
            println!(
                "{}",
                serde_json::to_string(&record.discard_capture_window(now, minutes)?)?
            );
            return Ok(());
        }
        if query == "--canvas-folders" {
            if arguments.next().is_some() {
                return Err("Unexpected folder query argument".into());
            }
            println!("{}", serde_json::to_string(&record.canvas_folders()?)?);
            return Ok(());
        }
        if query == "--brain-points" {
            if arguments.next().is_some() {
                return Err("Unexpected brain query argument".into());
            }
            println!("{}", serde_json::to_string(&record.brain_points()?)?);
            return Ok(());
        }
        if query == "--canvas-links" {
            if arguments.next().is_some() {
                return Err("Unexpected canvas link argument".into());
            }
            println!("{}", serde_json::to_string(&record.canvas_links()?)?);
            return Ok(());
        }
        if query == "--canvas-entry" || query == "--canvas-preview" {
            let id = arguments
                .next()
                .and_then(|arg| arg.into_string().ok())
                .ok_or("Expected an entry ID")?
                .parse()?;
            if arguments.next().is_some() {
                return Err("Unexpected entry query argument".into());
            }
            let entry = if query == "--canvas-preview" {
                record.canvas_preview(id)?
            } else {
                record.canvas_entry(id)?
            };
            println!("{}", serde_json::to_string(&entry)?);
            return Ok(());
        }
        if query == "--watch-vault" {
            let root = arguments
                .next()
                .map(PathBuf::from)
                .ok_or("Expected a Markdown vault directory")?;
            if arguments.next().is_some() {
                return Err("Unexpected vault argument".into());
            }
            cortexos::notes::watch_vault(&record, &root, |report| {
                println!("{}", serde_json::json!({"created": report.created, "revised": report.revised, "unchanged": report.unchanged, "renamed": report.renamed, "deleted": report.deleted}));
            }).map_err(std::io::Error::other)?;
            return Ok(());
        }
        if query == "--import-vault" {
            let root = arguments
                .next()
                .map(PathBuf::from)
                .ok_or("Expected a Markdown vault directory")?;
            if arguments.next().is_some() {
                return Err("Unexpected vault argument".into());
            }
            println!(
                "{}",
                serde_json::to_string(&record.import_vault(&root).map_err(std::io::Error::other)?)?
            );
            return Ok(());
        }
        if query == "--vault-daily-note" {
            let root = arguments
                .next()
                .map(PathBuf::from)
                .ok_or("Expected a vault directory")?;
            let date = arguments
                .next()
                .and_then(|arg| arg.into_string().ok())
                .ok_or("Expected a local date")?;
            if arguments.next().is_some() {
                return Err("Unexpected daily note argument".into());
            }
            let id = record
                .daily_note_for_vault(&root, &date)
                .map_err(std::io::Error::other)?;
            println!("{}", serde_json::json!({"id": id}));
            return Ok(());
        }
        if query == "--create-wiki-note" || query == "--daily-note" {
            let id = arguments
                .next()
                .and_then(|arg| arg.into_string().ok())
                .ok_or("Expected a note ID")?
                .parse()?;
            let target = arguments
                .next()
                .and_then(|arg| arg.into_string().ok())
                .ok_or("Expected a target")?;
            if arguments.next().is_some() {
                return Err("Unexpected wiki creation argument".into());
            }
            let id = if query == "--daily-note" {
                record.daily_note(id, &target)
            } else {
                record.create_wiki_note(id, &target)
            }
            .map_err(std::io::Error::other)?;
            println!("{}", serde_json::json!({"id": id}));
            return Ok(());
        }
        if query == "--wiki-targets" {
            let id = arguments
                .next()
                .and_then(|arg| arg.into_string().ok())
                .ok_or("Expected a note ID")?
                .parse()?;
            let prefix = arguments
                .next()
                .and_then(|arg| arg.into_string().ok())
                .ok_or("Expected a query")?;
            if arguments.next().is_some() {
                return Err("Unexpected wiki target argument".into());
            }
            println!(
                "{}",
                serde_json::to_string(&record.wiki_targets(id, &prefix)?)?
            );
            return Ok(());
        }
        if query == "--note-history" || query == "--note-edit" || query == "--note-restore" {
            let arguments = arguments
                .map(|arg| arg.into_string().map_err(|_| "Expected UTF-8"))
                .collect::<Result<Vec<_>, _>>()?;
            let result = match (query.to_str(), arguments.as_slice()) {
                (Some("--note-history"), [id]) => serde_json::to_value(record.note_history(id.parse()?)?)?,
                (Some("--note-edit"), [id, base, editor]) => {
                    use std::io::Read;
                    let mut content = Vec::new();
                    std::io::stdin().read_to_end(&mut content)?;
                    serde_json::json!({"version": record.append_edit(id.parse()?, base.parse()?, editor, &content).map_err(std::io::Error::other)?})
                }
                (Some("--note-restore"), [id, base, editor, version]) =>
                    serde_json::json!({"version": record.restore_revision(id.parse()?, base.parse()?, editor, version.parse()?).map_err(std::io::Error::other)?}),
                _ => return Err("Expected --note-history <id>, --note-edit <id> <base-version> <editor>, or --note-restore <id> <base-version> <editor> <version>".into()),
            };
            println!("{result}");
            return Ok(());
        }
        for id in record.search(query.to_str().ok_or("Query must be UTF-8")?, 100)? {
            println!("{id}");
        }
    } else {
        println!("Record ready");
    }
    Ok(())
}

const AGENT_USAGE: &str = "Usage: cortexos agent <command>

Connect coding agents:
  install [--only a,b] [--dry-run]   register cortexOS with installed agents and add its skill
  uninstall [--only a,b]             remove exactly what install added
  status                             which agents are connected
  (agents: claude-code, claude-desktop, codex, cursor, vscode, windsurf, gemini)

Use the record (JSON output, default record):
  find <words> [--limit N]           entries matching plain words, with previews
  read <id>                          one entry's full text
  recent [N]                         latest activity
  now                                what is happening right now
  apps [hours]                       foreground time per app (default 24 hours)
  coach [weeks]                      what pulls you out of focus and what it costs (default 4 weeks)
  coach on|off                       a gentle nudge when a known distraction pulls you out of focus (off by default)
  coach ignore|unignore <app|site>   that one isn't a distraction (or is again)
  journal [project] [--days N] [--md] a project's running journal, or the list of projects
  global [on|off <source|all>]       public world feeds: earthquakes, storms, launches, weather, air (all off until turned on)
  global location <lat> <lon>|off    your area for weather and air, rounded to about 10 km
  global fetch                       fetch every source that's on now
  brief <request> [--budget N]       exactly the context a request needs, in about N tokens (default 1200)
  autotag [run|undo <entry id>]      projects cortexOS filed things under; run a pass now
  model [<ollama model>|off]         the small local model for tagging and picking context, and whether the PC is free
  nudges [all]                       what your triggers told you
  trigger [list]                     your trigger rules
  trigger add <when> <then>          e.g. trigger add game private:120; trigger add title:Harbour context:Harbour;
                                     trigger add focus:90 nudge:Stand up and stretch; trigger add app:zoom resume
  trigger remove <id>                remove a rule
  hours [weeks]                      your best hours for focused work (default 8 weeks)
  person <name>|hide <name>|show <name>  one person's card, or hide them from cortexOS
  people                             who you talk to, most recent first
  reading [dismiss <url>]            pages you keep reopening but never read
  timesheet [days] [--csv]           time per project per day, by device and app (default 7 days)
  copies [days]                      what you copied, from where, and where it went
  source <text>                      where a paragraph came from (or pipe it in)
  fix <command>                      how you fixed this command's last failure
  done <id> [undo]                   mark a promise done (or open again)
  promises [open|done|all]           promises and decisions from your own writing
  downloads [days]                   recent downloads and their sources (default 7 days)
  origin <file>                      where a downloaded file came from
  context <project|folder|words> [--days N]
                                     everything recent about a project (default 14 days)
  resume                             where you left off before your latest break
  habits [days]                      routines learned from activity (default 28 days)
  games [days]                       game sessions and time per game (default 7 days)
  game <app> game|not-game|clear     mark an app as a game or not (detection never overrides it)
  log <summary> [--project PATH]     record what an agent just did
  event <kind> <summary> [--project PATH] [--files a,b] [--commands a,b] [--next TEXT] [--outcome O]
                                     record a decision, failure, lesson, todo or handoff for the next session
  handoff [project]                  the latest handoff an agent left for a project
  events [kind] [--project P] [--client C] [--days N] [--limit N] [--full]
                                     what agents recorded, newest first
  skills [words]                     your skills, synced across devices through cortexOS
  skill <name> [file]                one skill's SKILL.md (or a helper file)
  skills-sync [--dry-run]            put new local skills into cortexOS and install the others here
                                     (background recording does this every two minutes)
  skills-remove <name>               delete a skill everywhere
  health                             is the record working: sources, pauses, agent clients, warnings
  call <tool> [json]                 any MCP tool, e.g. call timeline '{\"start\":0,\"end\":9}'";

fn agent(arguments: Vec<String>) -> Result<(), Box<dyn Error>> {
    use cortexos::agent_kit::{self, Launch, Paths};
    use serde_json::json;
    let mut words = arguments.iter().map(String::as_str);
    let command = words.next().unwrap_or("help");
    let rest: Vec<&str> = words.collect();
    let flag = |name: &str| rest.iter().position(|word| *word == name).and_then(|i| rest.get(i + 1)).copied();
    let plain: Vec<&str> = {
        let mut plain = Vec::new();
        let mut skip = false;
        for word in &rest {
            if skip { skip = false; continue; }
            if matches!(*word, "--only" | "--limit" | "--project" | "--days" | "--budget" | "--files" | "--commands" | "--next" | "--outcome" | "--client") { skip = true; continue; }
            if !word.starts_with("--") { plain.push(*word); }
        }
        plain
    };
    let print = |value: serde_json::Value| -> Result<(), Box<dyn Error>> {
        println!("{}", serde_json::to_string_pretty(&value)?);
        Ok(())
    };
    match command {
        "install" | "uninstall" | "status" => {
            let paths = Paths::current()?;
            let only = agent_kit::parse_agents(flag("--only").unwrap_or(""))?;
            let dry_run = rest.contains(&"--dry-run");
            let outcomes = match command {
                "install" => agent_kit::install(&paths, &Launch::current()?, &only, dry_run),
                "uninstall" => agent_kit::uninstall(&paths, &only, dry_run),
                _ => agent_kit::status(&paths),
            };
            return print(serde_json::to_value(outcomes)?);
        }
        "help" | "--help" | "-h" => {
            println!("{AGENT_USAGE}");
            return Ok(());
        }
        _ => {}
    }
    let (tool, arguments) = match command {
        "find" => ("find", json!({"text": plain.join(" "), "limit": flag("--limit").map(str::parse::<u64>).transpose()?.unwrap_or(10)})),
        "read" => ("read_entry", json!({"id": plain.first().ok_or("Expected an entry ID")?.parse::<i64>()?})),
        "recent" => ("recent_activity", json!({"limit": plain.first().map(|n| n.parse::<u64>()).transpose()?.unwrap_or(20)})),
        "habits" => ("habits", json!({"days": plain.first().map(|n| n.parse::<i64>()).transpose()?.unwrap_or(28)})),
        "coach" => {
            let record = Record::open(&cortexos::record_location::default_record_path()?)?;
            match plain.first().copied() {
                Some("on" | "off") => {
                    record.set_focus_coach_nudges(plain[0] == "on").map_err(|err| err.to_string())?;
                    return print(json!({"nudges": record.focus_coach_nudges()}));
                }
                Some(word @ ("ignore" | "unignore")) => {
                    let target = plain[1..].join(" ");
                    if target.is_empty() {
                        return Err("Usage: cortexos agent coach ignore|unignore <app or site>".into());
                    }
                    let changed = record.set_focus_coach_ignored(&target, word == "ignore").map_err(|err| err.to_string())?;
                    return print(json!({"changed": changed, "ignored": record.focus_coach_ignored()}));
                }
                _ => ("focus_coach", json!({"weeks": plain.first().map(|n| n.parse::<i64>()).transpose()?.unwrap_or(4)})),
            }
        }
        "journal" => {
            let days = flag("--days").map(str::parse::<i64>).transpose()?.unwrap_or(30);
            let project = plain.join(" ");
            if rest.contains(&"--md") && !project.is_empty() {
                let record = Record::open(&cortexos::record_location::default_record_path()?)?;
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
                let offset = cortexos::habits::local_utc_offset_minutes();
                let journal = record.project_journal(&project, now, days, offset)?.ok_or_else(|| format!("No single project matches {project}"))?;
                print!("{}", journal.markdown(offset));
                return Ok(());
            }
            ("project_journal", json!({"project": project, "days": days}))
        }
        "global" => {
            use cortexos::global_data::{ALL, Source};
            let record = Record::open(&cortexos::record_location::default_record_path()?)?;
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
            let sources = |name: Option<&&str>| -> Result<Vec<Source>, Box<dyn Error>> {
                match name.copied() {
                    Some("all") => Ok(ALL.to_vec()),
                    Some(name) => Ok(vec![Source::parse(name).ok_or("Sources: earthquakes, storms, launches, weather, air, or all")?]),
                    None => Err("Name a source: earthquakes, storms, launches, weather, air, or all".into()),
                }
            };
            match plain.first().copied() {
                Some(state @ ("on" | "off")) => {
                    for source in sources(plain.get(1))? {
                        record.set_global(source, state == "on").map_err(|err| err.to_string())?;
                    }
                }
                Some("location") => match plain.get(1).copied() {
                    Some("off") => record.set_global_location(None).map_err(|err| err.to_string())?,
                    Some(lat) => {
                        let lon = plain.get(2).ok_or("Usage: cortexos agent global location <latitude> <longitude>")?;
                        record.set_global_location(Some((lat.parse()?, lon.parse()?))).map_err(|err| err.to_string())?;
                    }
                    None => return Err("Usage: cortexos agent global location <latitude> <longitude> | off".into()),
                },
                Some("fetch") => {
                    let report: Vec<serde_json::Value> = record.global_pass(now, None, true).into_iter().map(|(source, result)| match result {
                        Ok(count) => json!({"source": source, "items": count}),
                        Err(error) => json!({"source": source, "error": error}),
                    }).collect();
                    return print(json!({"fetched": report}));
                }
                _ => {}
            }
            let enabled: Vec<&str> = ALL.iter().filter(|s| record.global_enabled(**s)).map(|s| s.name()).collect();
            return print(json!({"enabled": enabled, "location": record.global_location(), "items": record.global_items(None, 20)?}));
        }
        "brief" => {
            let record = Record::open(&cortexos::record_location::default_record_path()?)?;
            let prompt = plain.join(" ");
            if prompt.trim().is_empty() {
                return Err("Usage: cortexos agent brief <request> [--budget N]".into());
            }
            let budget = flag("--budget").map(str::parse::<usize>).transpose()?.unwrap_or(cortexos::brief::DEFAULT_BUDGET);
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
            println!("{}", record.brief(&prompt, budget, now).map_err(|err| err.to_string())?);
            return Ok(());
        }
        "autotag" => {
            let record = Record::open(&cortexos::record_location::default_record_path()?)?;
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
            match plain.first().copied() {
                Some("run") => {
                    let proposed = record.discover_projects()?;
                    let by_folder = record.folder_tags(now)?;
                    let pass = record.auto_tag_pass(now, 256, &mut || None).map_err(|err| err.to_string())?;
                    return print(json!({"proposed": proposed, "by_folder": by_folder, "by_model": pass}));
                }
                Some("undo") => {
                    let id: i64 = plain.get(1).ok_or("Expected an entry id")?.parse()?;
                    return print(json!({"undone": record.undo_auto_tag(id)?}));
                }
                _ => return print(json!({"auto_tags": record.auto_tags(30)?})),
            }
        }
        "model" => {
            let record = Record::open(&cortexos::record_location::default_record_path()?)?;
            match plain.first().copied() {
                Some("off") => record.set_local_model(None).map_err(|err| err.to_string())?,
                Some(name) => record.set_local_model(Some(name)).map_err(|err| err.to_string())?,
                None => {}
            }
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
            let load = record.machine_load(now)?;
            return print(json!({"model": record.local_model_name(), "load": load, "busy": load.busy()}));
        }
        "nudges" => ("nudges", json!({"all": plain.first() == Some(&"all")})),
        "trigger" => {
            let record = Record::open(&cortexos::record_location::default_record_path()?)?;
            match plain.first().copied() {
                Some("add") => {
                    let when = plain.get(1).and_then(|w| cortexos::triggers::parse_when(w)).ok_or("Expected when: app:<name>, title:<words>, game or focus:<minutes>")?;
                    let then = cortexos::triggers::parse_then(&plain[2.min(plain.len())..].join(" ")).ok_or("Expected then: private:<minutes>, nudge:<text>, context:<project> or resume")?;
                    return print(json!({"id": record.add_trigger(&when, &then)?}));
                }
                Some("remove") => {
                    let id: i64 = plain.get(1).ok_or("Expected a trigger id")?.parse()?;
                    return print(json!({"removed": record.remove_trigger(id)?}));
                }
                _ => return print(json!({"triggers": record.triggers()?})),
            }
        }
        "hours" => ("best_hours", json!({"weeks": plain.first().map(|n| n.parse::<i64>()).transpose()?.unwrap_or(8)})),
        "person" => {
            if matches!(plain.first(), Some(&"hide") | Some(&"show")) {
                let who = plain[1..].join(" ");
                if who.is_empty() {
                    return Err("Usage: cortexos agent person hide|show <name or address>".into());
                }
                let record = Record::open(&cortexos::record_location::default_record_path()?)?;
                return print(json!({"changed": record.set_person_hidden(&who, plain[0] == "hide")?}));
            }
            ("person", json!({"who": plain.join(" ")}))
        }
        "people" => ("people", json!({})),
        "reading" => {
            if plain.first() == Some(&"dismiss") {
                let url = plain.get(1).ok_or("Usage: cortexos agent reading dismiss <url>")?;
                let record = Record::open(&cortexos::record_location::default_record_path()?)?;
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
                return print(json!({"dismissed": record.dismiss_reading(url, now)?}));
            }
            ("reading_queue", json!({}))
        }
        "timesheet" => {
            let days = plain.first().map(|n| n.parse::<i64>()).transpose()?.unwrap_or(7).clamp(1, 366);
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
            if rest.contains(&"--csv") {
                let record = Record::open(&cortexos::record_location::default_record_path()?)?;
                let sheet = record.timesheet(now - days * 86_400, now, cortexos::habits::local_utc_offset_minutes())?;
                print!("{}", sheet.csv());
                return Ok(());
            }
            ("timesheet", json!({"start": now - days * 86_400, "end": now}))
        }
        "copies" => ("copy_trail", json!({"days": plain.first().map(|n| n.parse::<i64>()).transpose()?.unwrap_or(1)})),
        "source" => {
            use std::io::Read;
            let mut text = plain.join(" ");
            if text.is_empty() {
                std::io::stdin().take(20_000).read_to_string(&mut text)?;
            }
            ("text_source", json!({"text": text}))
        }
        "fix" => ("past_fix", json!({"command": plain.join(" "), "cwd": std::env::current_dir().ok().map(|dir| dir.display().to_string())})),
        "done" => {
            let id: i64 = plain.first().ok_or("Usage: cortexos agent done <id> [undo]")?.parse()?;
            let undo = plain.get(1) == Some(&"undo");
            let record = Record::open(&cortexos::record_location::default_record_path()?)?;
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
            return print(json!({"id": id, "changed": record.set_commitment_done(id, !undo, now)?}));
        }
        "promises" => ("promises", json!({"status": plain.first().copied().unwrap_or("open")})),
        "downloads" => ("recent_downloads", json!({"days": plain.first().map(|n| n.parse::<i64>()).transpose()?.unwrap_or(7)})),
        "origin" => ("file_origin", json!({"path": plain.join(" ")})),
        "games" => {
            let days = plain.first().map(|n| n.parse::<i64>()).transpose()?.unwrap_or(7).clamp(1, 366);
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
            ("game_sessions", json!({"start": now - days * 86_400, "end": now}))
        }
        "game" => {
            let (Some(app), Some(kind)) = (plain.first(), plain.get(1)) else {
                return Err("Usage: cortexos agent game <app> game|not-game|clear".into());
            };
            let kind = match *kind {
                "game" | "not-game" => Some(*kind),
                "clear" => None,
                _ => return Err("Expected game, not-game or clear".into()),
            };
            let record = Record::open(&cortexos::record_location::default_record_path()?)?;
            record.set_app_kind(app, kind)?;
            return print(json!({"app": app, "kind": kind}));
        }
        "context" => {
            let days = flag("--days").map(str::parse::<i64>).transpose()?.unwrap_or(14);
            ("context_pack", json!({"target": plain.join(" "), "days": days}))
        }
        "resume" => ("where_did_i_leave_off", json!({})),
        "apps" => {
            let hours = plain.first().map(|n| n.parse::<i64>()).transpose()?.unwrap_or(24);
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
            ("app_usage", json!({"start": now - hours * 3600, "end": now}))
        }
        "now" => {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
            ("what_was_i_doing", json!({"at": now, "limit": 20}))
        }
        "log" => {
            let mut arguments = json!({"summary": plain.join(" ")});
            if let Some(project) = flag("--project") {
                arguments["project_path"] = json!(project);
            }
            ("log_work", arguments)
        }
        "skills" | "skill" | "skills-sync" | "skills-remove" => {
            let record = Record::open(&cortexos::record_location::default_record_path()?)?;
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
            match command {
                "skills" => ("skills", json!({"query": plain.join(" ")})),
                "skill" => {
                    let mut arguments = json!({"name": *plain.first().ok_or("Usage: cortexos agent skill <name> [file]")?});
                    if let Some(file) = plain.get(1) { arguments["file"] = json!(file); }
                    ("skill", arguments)
                }
                "skills-remove" => {
                    let name = plain.first().ok_or("Usage: cortexos agent skills-remove <name>")?;
                    return print(json!({"removed": record.skill_remove(name)?, "note": "Deleted from the record and every linked device. Copies already in agents' folders are left alone."}));
                }
                _ => {
                    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(std::path::PathBuf::from).ok_or("No home folder")?;
                    let dirs = cortexos::skills::default_dirs(&home);
                    let report = record.skills_sync(&dirs, now, !rest.contains(&"--dry-run"));
                    return print(json!({"folders": dirs.iter().map(|d| d.path.display().to_string()).collect::<Vec<_>>(), "report": report}));
                }
            }
        }
        "event" => {
            let kind = *plain.first().ok_or("Usage: cortexos agent event <work|decision|failure|lesson|handoff|todo> <summary> [--project PATH] [--files a,b] [--commands a,b] [--next TEXT] [--outcome success|failure|partial]")?;
            let mut arguments = json!({"kind": kind, "summary": plain[1..].join(" ")});
            let list = |value: &str| value.split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect::<Vec<_>>();
            if let Some(project) = flag("--project") { arguments["project_path"] = json!(project); }
            if let Some(files) = flag("--files") { arguments["files"] = json!(list(files)); }
            if let Some(commands) = flag("--commands") { arguments["commands"] = json!(list(commands)); }
            if let Some(next) = flag("--next") { arguments["next_steps"] = json!(next); }
            if let Some(outcome) = flag("--outcome") { arguments["outcome"] = json!(outcome); }
            ("log_event", arguments)
        }
        "handoff" => ("handoff", json!({"project": plain.join(" ")})),
        "events" => {
            let mut arguments = json!({});
            if let Some(kind) = plain.first() { arguments["kind"] = json!(kind); }
            if let Some(project) = flag("--project") { arguments["project"] = json!(project); }
            if let Some(client) = flag("--client") { arguments["client"] = json!(client); }
            if let Some(days) = flag("--days") { arguments["days"] = json!(days.parse::<i64>()?); }
            if let Some(limit) = flag("--limit") { arguments["limit"] = json!(limit.parse::<u64>()?); }
            if rest.contains(&"--full") { arguments["full"] = json!(true); }
            ("agent_events", arguments)
        }
        "health" | "doctor" => ("record_health", json!({})),
        "call" => {
            let tool = *plain.first().ok_or("Expected a tool name")?;
            let arguments = match plain.get(1) {
                Some(text) => serde_json::from_str(text)?,
                None => json!({}),
            };
            (tool, arguments)
        }
        other => return Err(format!("Unknown agent command {other}

{AGENT_USAGE}").into()),
    };
    let record = Record::open(&cortexos::record_location::default_record_path()?)?;
    let client = std::env::var("CORTEXOS_AGENT").unwrap_or_else(|_| "cli".into());
    match cortexos::mcp::call_tool(&record, &client, tool, &arguments) {
        Ok(value) => print(value),
        Err(message) => Err(message.into()),
    }
}

const GRAB_USAGE: &str = "Usage: cortexos grab [--delay SECONDS] | list [days] [words] | hotkey <keys>|off

Press the hotkey (Ctrl+Alt+G by default) and the text of the window in front is kept.
  grab [--delay N]       grab the window in front after N seconds (default 3), to try it
  list [days] [words]    grabs from the last N days (default 7), only those with all the words
  hotkey <keys>|off      e.g. ctrl+alt+g or ctrl+shift+f9; takes effect when the background recorder restarts";

fn grab_cli(args: Vec<String>) -> Result<(), Box<dyn Error>> {
    let record = Record::open(&cortexos::record_location::default_record_path()?)?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
    let output = match args.first().map(String::as_str) {
        Some("list") => {
            let days: i64 = args.get(1).and_then(|days| days.parse().ok()).unwrap_or(7);
            let words = args.iter().skip(if args.get(1).is_some_and(|days| days.parse::<i64>().is_ok()) { 2 } else { 1 }).cloned().collect::<Vec<_>>().join(" ");
            serde_json::json!({"grabs": record.screen_grabs(now - days.clamp(1, 3660) * 86_400, &words, 50).map_err(|err| err.to_string())?})
        }
        Some("hotkey") => {
            let keys = args.get(1).ok_or(GRAB_USAGE)?;
            record.set_grab_hotkey(keys).map_err(|err| err.to_string())?;
            serde_json::json!({"hotkey": record.grab_hotkey(), "note": "Restart the background recorder (sign out and in, or cortexos background install) for it to take effect."})
        }
        None | Some("--delay") => {
            #[cfg(windows)]
            {
                let delay: u64 = args.get(1).and_then(|delay| delay.parse().ok()).unwrap_or(3);
                eprintln!("Switch to the window to grab; reading it in {delay} s...");
                std::thread::sleep(std::time::Duration::from_secs(delay.min(60)));
                let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
                serde_json::to_value(cortexos::screen_grab::grab_foreground(&record, at).map_err(|err| err.to_string())?)?
            }
            #[cfg(not(windows))]
            {
                return Err("Screen grab is Windows-only for now".into());
            }
        }
        _ => return Err(GRAB_USAGE.into()),
    };
    println!("{}", serde_json::to_string_pretty(&output)?);
    Ok(())
}

const BACKUP_USAGE: &str = "Usage: cortexos backup <command>

  setup <folder> [--every HOURS] [--keep N]  encrypted backups to a folder (asks for a passphrase)
  now                                         make one now
  status                                      folder, last backup and the files there
  verify [file]                               check a backup opens (newest by default)
  restore <file> <new record path>            decrypt a backup into a new record (asks for the passphrase)
  off                                         stop scheduled backups (files are kept)

The passphrase is never stored; without it a backup can't be opened, even by cortexOS.
CORTEXOS_BACKUP_PASSPHRASE supplies it without a prompt.";

fn backup_cli(args: Vec<String>) -> Result<(), Box<dyn Error>> {
    let flag = |name: &str| args.iter().position(|arg| arg == name).and_then(|i| args.get(i + 1)).cloned();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
    let open = || Record::open(&cortexos::record_location::default_record_path()?).map_err(|err| -> Box<dyn Error> { err.into() });
    let output = match args.first().map(String::as_str) {
        Some("setup") => {
            let folder = args.get(1).filter(|arg| !arg.starts_with("--")).ok_or(BACKUP_USAGE)?;
            let every = flag("--every").map(|v| v.parse::<i64>()).transpose()?.unwrap_or(24);
            let keep = flag("--keep").map(|v| v.parse::<usize>()).transpose()?.unwrap_or(7);
            let passphrase = cortexos::backup::read_passphrase("Backup passphrase (12+ characters): ").map_err(|err| err.to_string())?;
            if std::env::var_os("CORTEXOS_BACKUP_PASSPHRASE").is_none()
                && cortexos::backup::read_passphrase("Again: ").map_err(|err| err.to_string())? != passphrase
            {
                return Err("The passphrases don't match".into());
            }
            let record = open()?;
            record.configure_backup(std::path::Path::new(folder), &passphrase, every, keep).map_err(|err| err.to_string())?;
            eprintln!("Write the passphrase down somewhere safe: without it no backup can be restored.");
            let file = record.backup_now(now).map_err(|err| err.to_string())?;
            serde_json::json!({"configured": true, "first": file})
        }
        Some("now") => serde_json::to_value(open()?.backup_now(now).map_err(|err| err.to_string())?)?,
        Some("status") | None => serde_json::to_value(open()?.backup_status(now).map_err(|err| err.to_string())?)?,
        Some("verify") => {
            let record = open()?;
            let file = match args.get(1) {
                Some(file) => PathBuf::from(file),
                None => PathBuf::from(&record.backup_status(now).map_err(|err| err.to_string())?.files.first().ok_or("No backups yet")?.path),
            };
            let passphrase = std::env::var("CORTEXOS_BACKUP_PASSPHRASE").ok();
            let bytes = record.verify_backup(&file, passphrase.as_deref()).map_err(|err| err.to_string())?;
            serde_json::json!({"file": file, "ok": true, "record_bytes": bytes})
        }
        Some("restore") => {
            let (Some(file), Some(target)) = (args.get(1), args.get(2)) else {
                return Err(BACKUP_USAGE.into());
            };
            let passphrase = cortexos::backup::read_passphrase("Backup passphrase: ").map_err(|err| err.to_string())?;
            let bytes = cortexos::backup::restore(std::path::Path::new(file), std::path::Path::new(target), &passphrase).map_err(|err| err.to_string())?;
            serde_json::json!({"restored": target, "record_bytes": bytes})
        }
        Some("off") => {
            open()?.disable_backup().map_err(|err| err.to_string())?;
            serde_json::json!({"configured": false})
        }
        _ => return Err(BACKUP_USAGE.into()),
    };
    println!("{}", serde_json::to_string_pretty(&output)?);
    Ok(())
}

/// Opens a URL in the default browser without a shell parsing it.
fn open_in_browser(url: &str) {
    let mut command = if cfg!(windows) {
        let mut command = std::process::Command::new("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else {
        std::process::Command::new("xdg-open")
    };
    let _ = command.arg(url).spawn();
}

/// Starts the desktop app installed beside this executable and returns at once.
fn open_desktop(view: Option<&str>) -> Result<(), Box<dyn Error>> {
    let view = match view {
        None | Some("brain") => None,
        Some("body") => Some("body"),
        Some(_) => return Err("Usage: cortexos open [brain|body]".into()),
    };
    let me = std::env::current_exe()?;
    let folder = me.parent().ok_or("cortexos has no folder")?;
    let desktop = folder.join(if cfg!(windows) { "cortexos-desktop.exe" } else { "cortexos-desktop" });
    let mut command = if desktop.exists() {
        let mut command = std::process::Command::new(&desktop);
        // On Windows the app is started directly and needs the record executable; the Linux and
        // macOS launchers beside cortexos add it themselves.
        if cfg!(windows) {
            command.arg(&me);
        }
        command
    } else if cfg!(target_os = "macos") {
        let mut command = std::process::Command::new("open");
        command.args(["-b", "org.cortexos.Desktop"]);
        command
    } else {
        return Err(format!("The cortexOS app was not found beside {}", me.display()).into());
    };
    if let Some(view) = view {
        command.env("CORTEXOS_OPEN_VIEW", view);
    }
    command.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    command.spawn()?;
    Ok(())
}
