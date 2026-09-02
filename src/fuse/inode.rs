

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::RwLock,
};

pub const ROOT_INODE: u64 = 1;

pub struct InodeTable {
    next_inode: RwLock<u64>,
    inode_to_path: RwLock<HashMap<u64, PathBuf>>,
    path_to_inode: RwLock<HashMap<PathBuf, u64>>,
}

impl InodeTable {
    pub fn new() -> Self {
        let root = PathBuf::from("/");

        let mut inode_to_path = HashMap::new();
        inode_to_path.insert(ROOT_INODE, root.clone());

        let mut path_to_inode = HashMap::new();
        path_to_inode.insert(root, ROOT_INODE);

        Self {
            next_inode: RwLock::new(ROOT_INODE + 1),
            inode_to_path: RwLock::new(inode_to_path),
            path_to_inode: RwLock::new(path_to_inode),
        }
    }

    pub fn inode_for_path(&self, path: &Path) -> u64 {
        let path = normalize_path(path);

        if let Some(inode) = self
            .path_to_inode
            .read()
            .unwrap()
            .get(&path)
            .copied()
        {
            return inode;
        }

        let mut path_to_inode =
            self.path_to_inode.write().unwrap();

        if let Some(inode) = path_to_inode.get(&path).copied() {
            return inode;
        }

        let mut next_inode =
            self.next_inode.write().unwrap();

        let inode = *next_inode;
        *next_inode += 1;

        path_to_inode.insert(path.clone(), inode);

        self.inode_to_path
            .write()
            .unwrap()
            .insert(inode, path);

        inode
    }

    pub fn path_for_inode(&self, inode: u64) -> Option<PathBuf> {
        self.inode_to_path
            .read()
            .unwrap()
            .get(&inode)
            .cloned()
    }

    pub fn contains_inode(&self, inode: u64) -> bool {
        self.inode_to_path
            .read()
            .unwrap()
            .contains_key(&inode)
    }
}

fn normalize_path(path: &Path) -> PathBuf {
    if path == Path::new("/") {
        return PathBuf::from("/");
    }

    let mut normalized = PathBuf::from("/");

    for component in path.components() {
        match component {
            std::path::Component::RootDir => {}

            std::path::Component::Normal(name) => {
                normalized.push(name);
            }

            _ => {}
        }
    }

    normalized
}






// pub const ROOT_INODE: u64 = 1;
// pub const KEY_INODE: u64 = 2;
// pub const PUB_INODE: u64 = 3;

// pub fn inode_for_name(name: &str) -> Option<u64> {
//     match name {
//         "key" => Some(KEY_INODE),
//         "pub" => Some(PUB_INODE),
//         _ => None,
//     }
// }

