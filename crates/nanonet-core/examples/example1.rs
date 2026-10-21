// A topology built through the Rust API instead of YAML.
use nanonet::config::SwitchType;
use nanonet::runtime::Runtime;
use nanonet::topology::Topology;

fn main() -> nanonet::Result<()> {
    let topology = Topology::new()
        .with_name("example1")
        .add_host("h1", "10.0.0.1", 24)
        .add_host("h2", "10.0.0.2", 24)
        .add_switch("s1", SwitchType::LinuxBridge)
        .connect("h1", "s1")
        .connect("h2", "s1")
        .build()?;

    let runtime = Runtime::deploy(topology)?;
    println!(
        "deployed {} hosts and {} links",
        runtime.hosts().len(),
        runtime.links().len()
    );
    println!("press Enter to tear down...");
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(())
}
