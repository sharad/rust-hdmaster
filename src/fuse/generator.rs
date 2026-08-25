


use std::ffi::CStr;

pub trait Generator: Send + Sync {
    fn generate(&self, name: &CStr) -> Vec<u8>;
}

pub struct FillerGenerator;

impl Generator for FillerGenerator {
    fn generate(&self, _name: &CStr) -> Vec<u8> {
        b"GENERATED CONTENT\n".to_vec()
    }
}


