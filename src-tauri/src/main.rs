// Ẩn cửa sổ console khi chạy bản phát hành trên Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    ban_dich_lib::run()
}
