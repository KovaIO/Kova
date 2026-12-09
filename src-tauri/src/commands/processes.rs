use crate::{
    metrics::models::SharedHistory,
    processes::{force_quit_process, quit_process},
};

#[tauri::command]
pub fn get_process_history(
    pid: u32,
    history: tauri::State<SharedHistory>,
) -> (Vec<f32>, Vec<u64>, Vec<u64>, Vec<usize>) {
    let h = history.lock().unwrap();

    // Global indices: bar clicks must map to get_snapshot's deque positions
    let mut cpu = Vec::new();
    let mut ram = Vec::new();
    let mut net = Vec::new();
    let mut indices = Vec::new();

    for (i, snap) in h.process_history.iter().enumerate() {
        if let Some(p) = snap.processes.iter().find(|p| p.pid == pid) {
            cpu.push(p.cpu_percent);
            ram.push(p.ram_bytes);
            net.push(p.net_bps);
            indices.push(i);
        }
    }

    (cpu, ram, net, indices)
}

#[tauri::command]
pub fn quit_process_cmd(pid: u32) -> Result<(), String> {
    quit_process(pid)
}

#[tauri::command]
pub fn force_quit_process_cmd(pid: u32) -> Result<(), String> {
    force_quit_process(pid)
}
