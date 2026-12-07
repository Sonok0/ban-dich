// Không mở cửa sổ dòng lệnh trên Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    cap_nhat_lib::run();
}
