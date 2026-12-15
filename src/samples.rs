use crate::{
    app::Section,
    model::{Allocation, DeviceUsage, Gpu, Memory, Process, Snapshot},
};

pub fn fleet() -> Vec<Section> {
    let mut sections = vec![
        section(
            "Pinned",
            vec![
                host(
                    "lab-a100-01",
                    "A100",
                    80,
                    &["lee", "lee", "lee", "lee", "jchen", "jchen", "", "mpatel"],
                ),
                host("titan", "RTX A6000", 48, &["ehansen", "ehansen", "lee", ""]),
            ],
        ),
        section(
            "Lab cluster",
            vec![
                host("lab-a100-03", "A100", 80, &["rbose", "tn,rb", "", ""]),
                host(
                    "h100-node3",
                    "H100",
                    80,
                    &["lee", "lee", "tnguyen", "tnguyen", "lee,rbose", "", "", ""],
                ),
                host("gpu-desk", "RTX 4090", 24, &[""]),
            ],
        ),
        section(
            "Department",
            vec![
                host(
                    "dept-v100-1",
                    "V100",
                    32,
                    &["aokafor", "aokafor", "", "mpatel"],
                ),
                host("rtx4090-ws", "RTX 4090", 24, &["jchen"]),
                host("cloud-l40s-a", "L40S", 48, &["lee", "lee", "lee", ""]),
            ],
        ),
    ];
    for tick in 1..=60 {
        refresh(&mut sections, tick);
    }
    sections
}

fn section(name: &str, hosts: Vec<Snapshot>) -> Section {
    Section {
        name: name.into(),
        collapsed: false,
        hosts,
    }
}

fn host(alias: &str, model: &str, gb: u64, users: &[&str]) -> Snapshot {
    let gpus = users
        .iter()
        .enumerate()
        .map(|(index, owners)| Gpu {
            index: index as u32,
            model: format!("{model} {gb}GB"),
            memory: Memory {
                total_mib: Some(gb * 1024),
                used_mib: None,
            },
            utilization: None,
            allocations: Some(
                owners
                    .split_terminator(',')
                    .map(|user| Allocation {
                        user: user.into(),
                        mib: 0,
                    })
                    .collect(),
            ),
            ..Default::default()
        })
        .collect();
    Snapshot {
        alias: alias.into(),
        ssh_user: "lee".into(),
        gpus,
        ..Default::default()
    }
}

pub fn refresh(sections: &mut [Section], tick: u64) {
    for (i, host) in sections.iter_mut().flat_map(|s| &mut s.hosts).enumerate() {
        let phase = tick as f32 * 0.45 + i as f32 * 3.7;
        host.load = Some(5.2 + phase.cos());
        host.cores = Some(32);
        host.logged_in = Some(vec!["lee".into(), "admin".into()]);
        host.uptime_secs = Some(194721 + tick);
        host.last_seen = Some(time::OffsetDateTime::now_utc());
        host.cpu_percent = Some((45. + 36. * phase.sin()) as u8);
        record(&mut host.cpu_history, host.cpu_percent.map(f32::from));
        let ram = 65536 * host.gpus.len() as u64;
        host.ram = Memory {
            used_mib: Some((ram as f32 * (0.5 + 0.17 * phase.cos())) as u64),
            total_mib: Some(ram),
        };
        let mut jobs = Vec::<Process>::new();
        for gpu in &mut host.gpus {
            let phase = phase + gpu.index as f32 * 1.4;
            let owners = gpu.allocations.as_mut().unwrap();
            if host.alias == "gpu-desk" {
                owners.clear();
                if tick % 10 >= 5 {
                    owners.push(Allocation {
                        user: host.ssh_user.clone(),
                        mib: 0,
                    });
                }
            }
            let utilization = if owners.is_empty() {
                0
            } else {
                (57. + 42. * phase.cos()) as u8
            };
            gpu.utilization = Some(utilization);
            record(&mut gpu.utilization_history, Some(utilization as f32));
            gpu.temperature_c = Some(31 + utilization as i32 / 2);
            gpu.power_w = Some(25. + utilization as f32 * 3.);
            gpu.power_limit_w = Some(350.);
            gpu.fan_percent = gpu.model.starts_with("RTX").then_some(50);
            gpu.sm_clock_mhz = Some(600 + utilization as u32 * 9);
            gpu.memory_clock_mhz = Some(1593);
            let capacity = gpu.memory.total_mib.unwrap();
            let fraction = 0.6 + 0.25 * (phase * 0.5).sin();
            let count = owners.len();
            for owner in owners.iter_mut() {
                owner.mib = (capacity as f32 * fraction) as u64 / count as u64;
                let user = &owner.user;
                let index = jobs.iter().position(|p| p.user.as_ref() == Some(user)).unwrap_or_else(|| {
                    let index = jobs.len();
                    jobs.push(Process {
                        pid: 14231 + index as u32 * 120,
                        start_ticks: Some(index as u64 + 1),
                        user: Some(user.clone()),
                        cpu_percent: Some(45. + 20. * phase.sin()),
                        runtime_secs: Some(tick + 983 * (index as u64 + 1)),
                        command: Some(format!("python train.py --config /home/{user}/experiments/config.yaml --epochs 100 --batch-size 64 --output /home/{user}/results")),
                        devices: vec![],
                    });
                    index
                });
                jobs[index].devices.push(DeviceUsage {
                    index: gpu.index,
                    mib: Some(owner.mib),
                });
            }
            gpu.memory.used_mib = Some(owners.iter().map(|a| a.mib).sum());
            record(
                &mut gpu.memory_history,
                gpu.memory
                    .used_mib
                    .map(|m| m as f32 * 100. / capacity as f32),
            );
        }
        host.processes = Some(jobs);
    }
}

fn record(values: &mut Vec<Option<f32>>, next: Option<f32>) {
    if values.len() == 60 {
        values.remove(0);
    }
    values.push(next);
}

#[test]
fn multi_gpu_job_keeps_its_identity_as_usage_changes() {
    let mut sections = fleet();
    let job = &sections[0].hosts[0].processes.as_ref().unwrap()[0];
    let pid = job.pid;
    let usage = job.memory_mib();
    assert_eq!(job.devices.len(), 4);
    refresh(&mut sections, 1);
    let job = &sections[0].hosts[0].processes.as_ref().unwrap()[0];
    assert_eq!(job.pid, pid);
    assert_ne!(job.memory_mib(), usage);
}

#[test]
fn sample_job_enters_and_leaves_the_live_summary() {
    let mut sections = fleet();
    let mine = |sections: &[Section]| {
        sections
            .iter()
            .flat_map(|s| &s.hosts)
            .map(Snapshot::mine)
            .sum::<usize>()
    };
    let baseline = mine(&sections);
    refresh(&mut sections, 5);
    assert_eq!(mine(&sections), baseline + 1);
    refresh(&mut sections, 10);
    assert_eq!(mine(&sections), baseline);
}
