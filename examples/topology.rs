// User's own Rust script
use nanonet_core::topology::Topology;
use nanonet_core::runtime::ActiveNetwork;

fn main() -> Result<(), std::io::Error> {
    let mut topo = Topology::new();

    // Programmatically build a linear topology of 5 hosts using a loop
    for i in 1..=5 {
        let host_name = format!("h{}", i);
        let ip_addr = format!("10.0.0.{}", i);
        topo.add_host(&host_name, Some(ip_addr));
        
        // Connect each host to a central switch
        topo.add_link(&host_name, "s1");
    }
    topo.add_switch("s1");

    println!("Deploying custom script topology...");
    
    // Deploy the active network in Linux
    let _network = ActiveNetwork::deploy(&topo)?;

    println!("Network is running! Press enter to exit and destroy network.");
    let mut input = String::new();
    std::io::stdin().read_line(&mut input)?;

    // Once main ends, _network goes out of scope, triggering the Drop trait 
    // and automagically cleaning up all the namespaces and links.
    Ok(())
}

/*
   let topo = Topology::new()
    .add_host("h1", "10.0.0.1")
    .add_host("h2", "10.0.0.2")
    .add_switch("s1")
    .connect("h1", "s1")
    .connect("h2", "s1");
 */