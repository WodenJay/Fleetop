use crate::{model::Snapshot, monitor::sample_frame, settings::Section};

pub fn training() -> Snapshot {
    let mut host = sample_frame(
        b"@fleetop:gpu
0, A100, 80, 100, 81920, Enabled
1, A100, 40, 200, 81920, Disabled
@fleetop:gpu-status 0
@fleetop:process
job 0 42 100
job 1 42 200
ps 42 lee 70 180
gpu 0
gpu 1
@fleetop:end
",
    );
    host.alias = "lab-a100-01".into();
    host
}

pub fn section() -> Section {
    let mut titan = sample_frame(
        b"@fleetop:gpu
0, RTX A6000, 0, 100, 49152, Disabled
@fleetop:gpu-status 0
@fleetop:process
job 0 57 100
ps 57 ehansen 1 15
gpu 0
@fleetop:end
",
    );
    titan.alias = "titan".into();
    titan.processes.as_mut().unwrap()[0].command = Some("train --output /home/ehansen".into());
    Section {
        name: "Lab".into(),
        collapsed: false,
        hosts: vec![training(), titan],
    }
}
