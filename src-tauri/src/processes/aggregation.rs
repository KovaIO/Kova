use std::collections::HashMap;

use crate::processes::FlatProcess;

pub fn aggregate_process_metrics(processes: &mut Vec<FlatProcess>) {
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut index_map: HashMap<u32, usize> = HashMap::new();

    for (idx, proc) in processes.iter().enumerate() {
        index_map.insert(proc.pid, idx);
    }

    for proc in processes.iter() {
        if let Some(parent) = proc.parent_pid {
            let parent_idx = index_map.get(&parent).copied();

            if let Some(idx) = parent_idx {
                let parent_name = processes[idx].name.to_lowercase();

                if parent_name != "explorer.exe" {
                    children.entry(parent).or_default().push(proc.pid);
                }
            }
        }
    }

    fn aggregate(
        pid: u32,
        processes: &mut Vec<FlatProcess>,
        children: &HashMap<u32, Vec<u32>>,
        index_map: &HashMap<u32, usize>,
    ) -> (f32, u64, u64) {
        let idx = index_map[&pid];

        let mut cpu = processes[idx].self_cpu_percent;
        let mut ram = processes[idx].self_ram_bytes;
        let mut net = processes[idx].self_net_bps;

        if let Some(childs) = children.get(&pid) {
            for child_pid in childs {
                let (c_cpu, c_ram, c_net) = aggregate(*child_pid, processes, children, index_map);

                cpu += c_cpu;
                ram += c_ram;
                net += c_net;
            }
        }

        processes[idx].cpu_percent = cpu;
        processes[idx].ram_bytes = ram;
        processes[idx].net_bps = net;

        (cpu, ram, net)
    }

    let roots: Vec<u32> = processes
        .iter()
        .filter(|p| match p.parent_pid {
            None => true,
            Some(parent_pid) => match index_map.get(&parent_pid) {
                None => true,
                Some(parent_idx) => {
                    let parent_name = processes[*parent_idx].name.to_lowercase();
                    parent_name == "explorer.exe"
                }
            },
        })
        .map(|p| p.pid)
        .collect();

    for pid in roots {
        aggregate(pid, processes, &children, &index_map);
    }
}

#[cfg(test)]
mod tests {
    use super::aggregate_process_metrics;
    use crate::processes::FlatProcess;

    fn proc(pid: u32, parent: Option<u32>, name: &str, cpu: f32, ram: u64, net: u64) -> FlatProcess {
        FlatProcess {
            pid,
            parent_pid: parent,
            name: name.into(),
            exe_path: None,
            started_at: 0,
            self_cpu_percent: cpu,
            self_ram_bytes: ram,
            self_net_bps: net,
            cpu_percent: 0.0,
            ram_bytes: 0,
            net_bps: 0,
            icon: None,
        }
    }

    #[test]
    fn sums_whole_subtree_exactly_once_per_node() {
        //   1 (root)
        //   ├── 2 ── 4
        //   ├── 3
        //   └── 5          (parent pid 99 missing -> own root)
        //   6              (parent is explorer.exe -> own root, not merged)
        //  100 explorer.exe (must NOT absorb 6)
        let mut ps = vec![
            proc(1, None, "root", 1.0, 100, 10),
            proc(2, Some(1), "child", 2.0, 200, 20),
            proc(3, Some(1), "child", 4.0, 400, 40),
            proc(4, Some(2), "grandchild", 8.0, 800, 80),
            proc(5, Some(99), "orphan", 16.0, 1600, 160),
            proc(6, Some(100), "explorer-child", 32.0, 3200, 320),
            proc(100, None, "explorer.exe", 64.0, 6400, 640),
        ];

        aggregate_process_metrics(&mut ps);

        // whole subtree, each node counted exactly once (double-count changes sums)
        assert_eq!(ps[0].cpu_percent, 15.0); // 1+2+4+8
        assert_eq!(ps[0].ram_bytes, 1500);
        assert_eq!(ps[0].net_bps, 150);
        assert_eq!(ps[1].cpu_percent, 10.0); // 2+8
        assert_eq!(ps[1].ram_bytes, 1000);
        assert_eq!(ps[2].cpu_percent, 4.0);
        assert_eq!(ps[3].cpu_percent, 8.0);
        // missing parent: root of its own, not silently dropped
        assert_eq!(ps[4].cpu_percent, 16.0);
        // explorer.exe children stay standalone instead of merging into explorer
        assert_eq!(ps[5].cpu_percent, 32.0);
        assert_eq!(ps[6].cpu_percent, 64.0);
    }
}
