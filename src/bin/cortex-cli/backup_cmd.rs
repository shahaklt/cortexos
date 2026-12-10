//! `cortex backup ...`

use cortexos::computer_backup as cb;
use std::error::Error;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

const HELP: &str = "cortex backup: an encrypted copy of your files and the cortexOS record
  cortex backup plan               what would be copied, and how big it is
  cortex backup to <folder>        choose where (an external drive); asks for a passphrase
  cortex backup [now]              copy what is new or changed
  cortex backup status             when the last copy was made
  cortex backup skip <name|path>   leave something out
  cortex backup restore <out-folder> [path]   get files back (never overwrites)";

fn settings_path() -> Result<PathBuf, Box<dyn Error>> {
    Ok(cortexos::cortex::models::Config::path()?.with_file_name("computer-backup.json"))
}

fn size(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 { format!("{:.1} GB", b / 1e9) } else if b >= 1e6 { format!("{:.0} MB", b / 1e6) } else { format!("{:.0} KB", b / 1e3) }
}

/// Free bytes on the volume holding `path`, as `df` reports it.
fn free_bytes(path: &Path) -> Option<u64> {
    let out = std::process::Command::new("df").args(["-Pk"]).arg(path).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines().nth(1)?.split_whitespace().nth(3)?.parse::<u64>().ok().map(|k| k * 1024)
}

fn passphrase() -> Result<String, Box<dyn Error>> {
    if let Ok(p) = std::env::var("CORTEX_BACKUP_PASSPHRASE") {
        return Ok(p);
    }
    let terminal = std::io::stdin().is_terminal();
    let echo = |on: bool| { if terminal { let _ = std::process::Command::new("stty").arg(if on { "echo" } else { "-echo" }).status(); } };
    eprint!("passphrase (12+ characters, write it down: without it the backup cannot be opened): ");
    std::io::stderr().flush()?;
    echo(false);
    let mut line = String::new();
    let read = std::io::stdin().read_line(&mut line);
    echo(true);
    eprintln!();
    read?;
    Ok(line.trim_end_matches(['\r', '\n']).to_owned())
}

/// A consistent copy of the record, placed in the home folder's data directory so it is backed up.
fn snapshot_record() -> Result<(), Box<dyn Error>> {
    let record = crate::open_record()?;
    let target = settings_path()?.with_file_name("record-copy.db");
    cb::copy_record(&record, &target)?;
    Ok(())
}

pub fn run(args: &[&str]) -> Result<(), Box<dyn Error>> {
    let home = PathBuf::from(std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).ok_or("no home folder")?);
    let stored = settings_path()?;
    let settings = cb::Settings::load(&stored);
    let need = || settings.clone().ok_or("no destination yet: `cortex backup to /Volumes/<your drive>`");
    match args.first().copied() {
        Some("plan") => {
            let extra = settings.as_ref().map(|s| s.skip.clone()).unwrap_or_default();
            let scan = cb::scan(&home, settings.as_ref().map(|s| s.destination.as_path()), &extra);
            for (folder, bytes) in scan.by_folder().into_iter().take(15) {
                println!("{:>10}  {folder}", size(bytes));
            }
            println!("{:>10}  total, {} files", size(scan.bytes), scan.files.len());
            if !scan.unreadable.is_empty() { println!("{} folders could not be read (give your terminal Full Disk Access to include them)", scan.unreadable.len()); }
            if scan.placeholders > 0 { println!("{} files are only in the cloud and are left there", scan.placeholders); }
        }
        Some("to") => {
            let folder = args.get(1).ok_or("backup to <folder>")?;
            let made = cb::configure(Path::new(folder), &passphrase()?, &home)?;
            made.save(&stored)?;
            println!("backups go to {}. Run `cortex backup` to make the first one.", made.destination.display());
        }
        None | Some("now") => {
            let s = need()?;
            if let Err(e) = snapshot_record() { eprintln!("the record copy failed, going on without it: {e}"); }
            eprintln!("looking at your files...");
            let scan = cb::scan(&home, Some(&s.destination), &s.skip);
            let (pending, free) = (cb::pending_bytes(&s, &scan), free_bytes(&s.destination));
            if free.is_some_and(|f| f < pending) {
                return Err(format!("{} to copy but only {} free on {}. Use a bigger drive, or `cortex backup skip <folder>` (see `cortex backup plan`).", size(pending), size(free.unwrap_or(0)), s.destination.display()).into());
            }
            eprintln!("{} files, {} new or changed", scan.files.len(), size(pending));
            let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs();
            let r = cb::run(&s, &scan, stamp, &|done, total| eprintln!("  {done} / {total}"))?;
            println!("backed up {} files ({} new, {}), {} unchanged", r.files, r.stored, size(r.stored_bytes), r.unchanged);
            if !r.failed.is_empty() { println!("{} files could not be read, for example {}", r.failed.len(), r.failed.iter().take(3).cloned().collect::<Vec<_>>().join(", ")); }
            if !scan.unreadable.is_empty() { println!("{} folders could not be read (Full Disk Access)", scan.unreadable.len()); }
        }
        Some("status") => {
            let s = need()?;
            match cb::status(&s)? {
                (0, _, _) => println!("destination {} · no backup yet", s.destination.display()),
                (n, files, when) => {
                    let age = when.map(|w| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs().saturating_sub(w)) / 3600);
                    println!("destination {} · {n} snapshot(s) · newest has {files} files, {} hours old", s.destination.display(), age.unwrap_or(0));
                }
            }
        }
        Some("skip") => {
            let mut s = need()?;
            let what = args[1..].join(" ");
            if what.is_empty() { return Err("backup skip <name or home-relative path>".into()); }
            s.skip.push(what.clone());
            s.save(&stored)?;
            println!("leaving out {what}");
        }
        Some("restore") => {
            let s = need()?;
            let out = args.get(1).ok_or("backup restore <out-folder> [path]")?;
            std::fs::create_dir_all(out)?;
            let (written, existing) = cb::restore(&s, &args[2..].join(" "), Path::new(out))?;
            println!("restored {written} files into {out}; {existing} already there and left alone");
        }
        _ => println!("{HELP}"),
    }
    Ok(())
}
