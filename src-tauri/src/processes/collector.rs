use std::collections::HashMap;

use sysinfo::System;

use crate::{
    apps::get_process_icon,
    processes::{FlatProcess, ProcessMeta},
};

pub fn collect_processes(
    sys: &System,
    net_map: &HashMap<u32, u64>,
    metadata_cache: &mut HashMap<u32, ProcessMeta>,
) -> Vec<FlatProcess> {
    let mut alive = HashMap::<u32, bool>::new();

    let processes = sys
        .processes()
        .iter()
        .map(|(pid, proc)| {
            let pid = pid.as_u32();

            alive.insert(pid, true);

            let meta = metadata_cache.entry(pid).or_insert_with(|| {
                let exe_path = proc.exe().map(|p| p.to_string_lossy().to_string());

                let icon =
                    get_process_icon(proc.name().to_string_lossy().as_ref(), exe_path.as_deref());

                ProcessMeta {
                    name: proc.name().to_string_lossy().into_owned(),
                    icon,
                    started_at: proc.start_time(),
                    exe_path: proc.exe().map(|p| p.to_string_lossy().to_string()),
                }
            });

            let net_bps = net_map.get(&pid).copied().unwrap_or(0);

            let cpu_cores = sys.cpus().len().max(1) as f32;

            FlatProcess {
                pid,
                parent_pid: proc.parent().map(|p| p.as_u32()),

                name: meta.name.clone(),

                exe_path: meta.exe_path.clone(),
                started_at: meta.started_at,

                self_cpu_percent: proc.cpu_usage() / cpu_cores,
                self_ram_bytes: proc.memory(),
                self_net_bps: net_bps,

                cpu_percent: proc.cpu_usage() / cpu_cores,
                ram_bytes: proc.memory(),
                net_bps,

                icon: meta.icon.clone(),
            }
        })
        .collect::<Vec<_>>();

    // Dead PIDs would otherwise keep their meta (icons are base64) forever
    metadata_cache.retain(|pid, _| alive.contains_key(pid));

    processes
}
