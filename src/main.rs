use corpusbrain::Record;
use std::{error::Error, path::PathBuf};

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args_os().skip(1);
    let Some(path) = arguments.next().map(PathBuf::from) else {
        eprintln!("Usage: corpusbrain <database> [FTS5 query]");
        std::process::exit(2);
    };
    let record = Record::open(&path)?;
    if let Some(query) = arguments.next() {
        for id in record.search(query.to_str().ok_or("Query must be UTF-8")?, 100)? {
            println!("{id}");
        }
    } else {
        println!("Record ready");
    }
    Ok(())
}
