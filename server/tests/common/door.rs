use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

/// A way to a database that a test can close.
pub struct Door {
    address: SocketAddr,
    target: String,
    closed: Arc<AtomicBool>,
    open: Arc<Mutex<Vec<TcpStream>>>,
}

fn target(url: &str) -> String {
    let rest = url.split_once("://").unwrap().1;
    let host = rest.split(['/', '?']).next().unwrap();

    host.rsplit('@').next().unwrap().to_string()
}

fn copy(mut from: TcpStream, mut to: TcpStream) {
    let mut bytes = [0; 8192];

    while let Ok(size @ 1..) = from.read(&mut bytes) {
        if to.write_all(&bytes[..size]).is_err() {
            break;
        }
    }

    let _ = from.shutdown(Shutdown::Both);
    let _ = to.shutdown(Shutdown::Both);
}

impl Door {
    pub fn open(url: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();

        let door = Self {
            address: listener.local_addr().unwrap(),
            target: target(url),
            closed: Arc::default(),
            open: Arc::default(),
        };
        let (closed, open, target) = (door.closed.clone(), door.open.clone(), door.target.clone());

        thread::spawn(move || {
            for client in listener.incoming().flatten() {
                if closed.load(Ordering::SeqCst) {
                    continue;
                }

                let server = TcpStream::connect(&target).unwrap();

                open.lock().unwrap().extend([client.try_clone().unwrap(), server.try_clone().unwrap()]);

                let (back, forth) = (server.try_clone().unwrap(), client.try_clone().unwrap());

                thread::spawn(move || copy(client, server));
                thread::spawn(move || copy(back, forth));
            }
        });

        door
    }

    /// The address of the same database through this door.
    pub fn address(&self, url: &str) -> String {
        url.replacen(&self.target, &self.address.to_string(), 1)
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);

        for stream in self.open.lock().unwrap().drain(..) {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    pub fn reopen(&self) {
        self.closed.store(false, Ordering::SeqCst);
    }
}
