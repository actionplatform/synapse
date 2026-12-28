use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::time::{Duration, Instant};

fn files() {
    let mut names: Vec<String> = fs::read_dir("/in")
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();

    let mut out = fs::File::create("/out/list.txt").unwrap();

    for name in &names {
        let text = fs::read_to_string(format!("/in/{name}")).unwrap();
        writeln!(out, "{name}={text}").unwrap();
    }

    drop(out);

    let mut out = fs::OpenOptions::new().append(true).open("/out/list.txt").unwrap();
    out.write_all(b"end\n").unwrap();
    drop(out);

    fs::create_dir("/out/scratch").unwrap();
    fs::write("/out/scratch/a", "0123456789").unwrap();

    let mut file = fs::File::open("/out/scratch/a").unwrap();
    let mut tail = String::new();
    file.seek(SeekFrom::End(-3)).unwrap();
    file.read_to_string(&mut tail).unwrap();
    assert_eq!(tail, "789");
    assert_eq!(file.metadata().unwrap().len(), 10);
    drop(file);

    fs::rename("/out/scratch/a", "/out/moved.txt").unwrap();
    fs::remove_dir("/out/scratch").unwrap();
    fs::write("/out/gone.txt", "x").unwrap();
    fs::remove_file("/out/gone.txt").unwrap();
}

fn isolation() {
    assert!(fs::write("/in/new.txt", "x").is_err());
    assert!(fs::write("/in/a.txt", "x").is_err());
    assert!(fs::remove_file("/in/a.txt").is_err());
    assert!(fs::read("/etc/passwd").is_err());
    assert!(fs::read("/in/../../etc/passwd").is_err());
    assert!(std::net::TcpStream::connect("127.0.0.1:80").is_err());
    assert_eq!(std::env::vars().count(), 0);
}

fn time() {
    let started = Instant::now();
    std::thread::sleep(Duration::from_millis(120));
    assert!(started.elapsed() >= Duration::from_millis(100));
}

fn memory() {
    let mut blocks: Vec<Vec<u8>> = Vec::new();

    loop {
        blocks.push(vec![1; 1 << 20]);
        std::hint::black_box(&blocks);
    }
}

fn disk() {
    let mut out = fs::File::create("/out/big").unwrap();
    let block = vec![0u8; 1 << 20];

    while out.write_all(&block).is_ok() {}

    std::process::exit(9);
}

fn main() {
    println!("a line that nobody reads");

    match std::env::args().nth(1).as_deref() {
        Some("files") => files(),
        Some("isolation") => isolation(),
        Some("time") => time(),
        Some("memory") => memory(),
        Some("disk") => disk(),
        Some("loop") => loop {
            std::hint::spin_loop();
        },
        Some("exit") => std::process::exit(3),
        _ => std::process::exit(64),
    }
}
