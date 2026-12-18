// 发布版在 Windows 上不弹出额外的控制台窗口，请勿删除
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if std::env::args_os().len() > 1 {
        // Windows 发布版默认没有控制台，CLI 复用父进程的终端。
        #[cfg(all(windows, not(debug_assertions)))]
        {
            #[link(name = "kernel32")]
            extern "system" {
                fn AttachConsole(process_id: u32) -> i32;
            }
            // SAFETY: ATTACH_PARENT_PROCESS 是 Windows 约定的父进程标识，不传指针。
            unsafe {
                AttachConsole(u32::MAX);
            }
        }
        std::process::exit(agent_loom_lib::cli::run());
    }
    agent_loom_lib::run()
}
