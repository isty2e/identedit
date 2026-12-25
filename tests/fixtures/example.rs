unsafe extern "C" {
    fn foreign_function(value: i32) -> i32;
    safe fn checked(value: i32) -> i32;
    pub safe static CAPACITY: usize;
    unsafe static mut BUFFER: u8;
    #[cfg(any())]
    safe static r#ref: u32 = 1;
}

pub struct Processor {
    value: i32,
}

pub enum Mode {
    Fast,
    Slow,
}

impl Processor {
    pub fn helper(&self) -> i32 {
        self.value + 1
    }
}

pub fn process_data(value: i32) -> i32 {
    value + 1
}
