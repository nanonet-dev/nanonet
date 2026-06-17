// User's own Rust script
use nanonet::topology::Topology;
use nanonet::config::SwitchType;

fn main() {

    println!("This is an example.");

    Topology::new()
        .add_host("h1","10.0.0.1", 24)
        .add_host("h2","10.0.0.2", 24)
        .add_switch("s1", SwitchType::LinuxBridge)
        .connect("h1", "s1")
        .connect("h1", "s1")
        .run();
}
