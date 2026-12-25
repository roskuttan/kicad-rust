//! Prints what is in a file as XML, also for the older binary ones: `look FILE`.

fn print(n: &ecad_eagle::Node, depth: usize) {
    let values: String = n.attributes.iter().map(|(k, v)| format!(" {k}={v:?}")).collect();
    println!("{:depth$}<{}{values}>{}", "", n.name, n.text.trim().replace('\n', " "));
    n.children.iter().for_each(|c| print(c, depth + 1));
}

fn main() {
    let path = std::env::args().nth(1).expect("a file");
    let data = std::fs::read(path).expect("a file");
    print(&ecad_eagle::drawing(&data).expect("a file of Eagle"), 0);
}
