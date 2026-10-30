#![windows_subsystem = "windows"]
static PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.zip"));
fn main() {
    focuspocus_setup::setup_main(PAYLOAD);
}
