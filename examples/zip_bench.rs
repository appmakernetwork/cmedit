//! Reproducible ZIP container benchmark.
//! Exercises central-directory open, plain ZIP listing, member extraction,
//! and office package loading from real files on disk.
use cmedit_rs::formats::{docx::Book, office, zip::Archive};
use std::{
    env,
    fs::{self, File},
    hint::black_box,
    path::{Path, PathBuf},
    time::Instant,
};

const FNV_OFFSET: u64 = 14695981039346656037;
const FNV_PRIME: u64 = 1099511628211;

fn fnv_bytes(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h = (h ^ b as u64).wrapping_mul(FNV_PRIME);
    }
    h
}

fn fnv_u64(h: u64, v: u64) -> u64 {
    fnv_bytes(h, &v.to_le_bytes())
}

fn open_cd(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let start = Instant::now();
    let archive = Archive::open(File::open(path)?)?;
    let mut hits = 0usize;
    let mut queries = 0usize;
    let step = (archive.entries.len() / 500).max(1);
    for idx in (0..archive.entries.len()).step_by(step) {
        let name = archive.entries[idx].name.as_str();
        hits += usize::from(archive.has(name));
        queries += 1;
    }
    for i in 0..500 {
        let miss = format!("missing/path/entry_{i:06}.dat");
        hits += usize::from(archive.has(&miss));
        queries += 1;
    }
    let elapsed = start.elapsed();
    let mut hash = FNV_OFFSET;
    hash = fnv_u64(hash, archive.entries.len() as u64);
    hash = fnv_u64(hash, hits as u64);
    for e in &archive.entries {
        hash = fnv_bytes(hash, e.name.as_bytes());
        hash = fnv_u64(hash, e.size);
    }
    black_box(&archive);
    println!(
        "open-cd\t{:.3}\tentries={}\tqueries={}\thits={}\thash={hash:016x}",
        elapsed.as_secs_f64() * 1000.0,
        archive.entries.len(),
        queries,
        hits
    );
    Ok(())
}

fn listing(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let start = Instant::now();
    let reader = office::open(File::open(path)?)?;
    let elapsed = start.elapsed();
    let mut hash = FNV_OFFSET;
    let mut bytes = 0usize;
    for chunk in reader.body().chunks() {
        bytes += chunk.len();
        hash = fnv_bytes(hash, chunk.as_bytes());
    }
    black_box(&reader);
    println!(
        "listing\t{:.3}\tbytes={}\thash={hash:016x}",
        elapsed.as_secs_f64() * 1000.0,
        bytes
    );
    Ok(())
}

fn members(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let start = Instant::now();
    let mut archive = Archive::open(File::open(path)?)?;
    let names: Vec<String> = archive
        .entries
        .iter()
        .filter(|e| !e.directory && e.name.starts_with("bench/"))
        .map(|e| e.name.clone())
        .collect();
    let mut total = 0usize;
    let mut hash = FNV_OFFSET;
    for name in &names {
        let data = archive.member(name)?;
        total += data.len();
        hash = fnv_bytes(hash, &data);
        black_box(data);
    }
    let elapsed = start.elapsed();
    println!(
        "members\t{:.3}\tcount={}\tbytes={}\thash={hash:016x}",
        elapsed.as_secs_f64() * 1000.0,
        names.len(),
        total
    );
    Ok(())
}

fn sorted_files(dir: &Path) -> Result<Vec<PathBuf>, Box<dyn std::error::Error>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir)? {
        let p = entry?.path();
        if p.is_file() {
            paths.push(p);
        }
    }
    paths.sort();
    Ok(paths)
}

fn docx_corpus_office(dir: &Path, iters: usize) -> Result<(), Box<dyn std::error::Error>> {
    let paths = sorted_files(dir)?;
    let start = Instant::now();
    let mut hash = FNV_OFFSET;
    let mut total_bytes = 0usize;
    for _ in 0..iters {
        for p in &paths {
            let reader = office::open(File::open(p)?)?;
            for chunk in reader.body().chunks() {
                total_bytes += chunk.len();
                hash = fnv_bytes(hash, chunk.as_bytes());
            }
            if let Some(list) = &reader.listing {
                for chunk in list.chunks() {
                    hash = fnv_bytes(hash, chunk.as_bytes());
                }
            }
            black_box(reader);
        }
    }
    let elapsed = start.elapsed();
    println!(
        "docx-corpus-office\t{:.3}\tfiles={}\titers={}\tbytes={}\thash={hash:016x}",
        elapsed.as_secs_f64() * 1000.0,
        paths.len(),
        iters,
        total_bytes
    );
    Ok(())
}

fn docx_corpus_book(dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let paths = sorted_files(dir)?;
    let start = Instant::now();
    let mut hash = FNV_OFFSET;
    let mut pages = 0usize;
    for p in &paths {
        if let Ok(book) = Book::open(File::open(p)?, &|_, _, _| None, &|| false) {
            let n = cmedit_rs::vector::pages::Source::count(&book);
            pages += n;
            hash = fnv_u64(hash, n as u64);
            black_box(book);
        }
    }
    let elapsed = start.elapsed();
    println!(
        "docx-corpus-book\t{:.3}\tfiles={}\tpages={}\thash={hash:016x}",
        elapsed.as_secs_f64() * 1000.0,
        paths.len(),
        pages
    );
    Ok(())
}

fn office_single(label: &str, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let start = Instant::now();
    let reader = office::open(File::open(path)?)?;
    let elapsed = start.elapsed();
    let mut hash = FNV_OFFSET;
    let mut bytes = 0usize;
    for part in &reader.parts {
        for chunk in part.body.chunks() {
            bytes += chunk.len();
            hash = fnv_bytes(hash, chunk.as_bytes());
        }
    }
    if let Some(list) = &reader.listing {
        for chunk in list.chunks() {
            hash = fnv_bytes(hash, chunk.as_bytes());
        }
    }
    black_box(&reader);
    println!(
        "{label}\t{:.3}\tparts={}\tbytes={}\thash={hash:016x}",
        elapsed.as_secs_f64() * 1000.0,
        reader.parts.len(),
        bytes
    );
    Ok(())
}

fn docx_large_book(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let start = Instant::now();
    let book = Book::open(File::open(path)?, &|_, _, _| None, &|| false)?;
    let elapsed = start.elapsed();
    let pages = cmedit_rs::vector::pages::Source::count(&book);
    let mut hash = FNV_OFFSET;
    hash = fnv_u64(hash, pages as u64);
    hash = fnv_u64(hash, book.retained() as u64);
    black_box(&book);
    println!(
        "docx-large-book\t{:.3}\tpages={}\tretained={}\thash={hash:016x}",
        elapsed.as_secs_f64() * 1000.0,
        pages,
        book.retained()
    );
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.len() < 2 {
        return Err(
            "usage: zip_bench <open-cd|listing|members|docx-corpus-office|docx-corpus-book|xlsx|ods|docx-large-open|docx-large-book> <path> [iters]".into(),
        );
    }
    let path = PathBuf::from(&args[1]);
    match args[0].as_str() {
        "open-cd" => open_cd(&path),
        "listing" => listing(&path),
        "members" => members(&path),
        "docx-corpus-office" => {
            let iters = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(10);
            docx_corpus_office(&path, iters)
        }
        "docx-corpus-book" => docx_corpus_book(&path),
        "xlsx" => office_single("xlsx", &path),
        "ods" => office_single("ods", &path),
        "docx-large-open" => office_single("docx-large-open", &path),
        "docx-large-book" => docx_large_book(&path),
        other => Err(format!("unknown mode: {other}").into()),
    }
}
