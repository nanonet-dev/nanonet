use std::fs::{self, File};
use std::path::PathBuf;

use nix::sched::{unshare, CloneFlags};
use nix::unistd::{fork, ForkResult};
use nix::mount::{mount, umount2, MsFlags, MntFlags};
use nix::sys::wait::waitpid;

const NETNS_RUN_DIR: &str = "/var/run/netns";

pub struct Namespace {
    name: String,
    path: PathBuf,
}

impl Namespace {
    pub fn new(name: &str) -> Self {
        let path: PathBuf = PathBuf::from(format!("{}/{}", NETNS_RUN_DIR, name));
        Self {
            name: name.to_string(), 
            path,
        }
    }

    pub fn create(&self) {
        // Ensure the /var/run/netns directory and the target file exist
        std::fs::create_dir_all(NETNS_RUN_DIR).unwrap();
        File::create(&self.path).unwrap();

        // fork -> unshare -> mount -> exit
        // fork
        match unsafe { fork() }.expect("Fork failed") {
            ForkResult::Parent { child } => {
                // Parent waits for the child to finish setting up the mount
                waitpid(child, None).expect("Waiting for child failed");
            }
            ForkResult::Child => {
                // unshare
                unshare(CloneFlags::CLONE_NEWNET).unwrap();

                // bind mount
                mount(
                    Some("/proc/self/ns/net"),
                    &self.path,
                    None::<&str>,
                    MsFlags::MS_BIND,
                    None::<&str>,
                ).unwrap();
                
                // make the mount private
                mount(
                    None::<&str>,
                    &self.path,
                    None::<&str>,
                    MsFlags::MS_PRIVATE,
                    None::<&str>,
                ).unwrap();

                // exit child process
                std::process::exit(0);
            }
        }
    }

    pub fn delete(&self) {
        if !self.exists() {
            return;
        }

        if let Err(e) = umount2(&self.path, MntFlags::MNT_DETACH) {
            // If it wasn't actually mounted, we can ignore the error and proceed to delete the file.
            // Otherwise, log or handle the error.
            eprintln!("Warning: Failed to unmount {:?}: {}", self.path, e);
        }

        fs::remove_file(&self.path).unwrap();      
    }

    pub fn enter(&self) {
        // setns
    } 

    pub fn exists(&self) -> bool {
        self.path.exists()
    }
}
