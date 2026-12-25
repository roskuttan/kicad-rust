//! Talks to `ecad serve` as a language model's program does.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

const BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew") (paper "A4")
(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) (net 0 "") (net 1 "GND")
(footprint "Pin" (layer "F.Cu") (uuid "f1") (at 10 200)
  (property "Reference" "J1" (at 0 -1.5) (layer "F.SilkS") (uuid "p1") (effects (font (size 1 1) (thickness 0.15))))
  (pad "1" thru_hole circle (at 0 0) (size 1.7 1.7) (drill 1) (layers "*.Cu" "*.Mask") (net 1 "GND") (uuid "a1"))))
"#;

struct Client {
    server: Child,
    to: ChildStdin,
    from: BufReader<ChildStdout>,
}

impl Client {
    fn new(board: &Path) -> Client {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ecad"));
        command.arg("serve").arg(board).stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut server = command.spawn().unwrap();
        let (to, from) = (server.stdin.take().unwrap(), server.stdout.take().unwrap());
        Client { server, to, from: BufReader::new(from) }
    }

    fn line(&mut self, line: &str) -> Value {
        writeln!(self.to, "{line}").unwrap();
        let mut answer = String::new();
        self.from.read_line(&mut answer).unwrap();
        serde_json::from_str(&answer).unwrap()
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        let m = json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params});
        let answer = self.line(&m.to_string());
        assert_eq!(answer["id"], 7);
        answer
    }

    /// The text that a tool gives, after "error: " if it could not do it.
    fn tool(&mut self, name: &str, arguments: Value) -> String {
        let a = self.ask("tools/call", json!({"name": name, "arguments": arguments}));
        let result = &a["result"];
        let text = result["content"][0]["text"].as_str().unwrap_or_else(|| panic!("{a}"));
        if result["isError"] == true { format!("error: {text}") } else { text.to_owned() }
    }

    fn run(&mut self, script: &str) -> String {
        self.tool("run", json!({"script": script}))
    }

    fn edit(&mut self, old: &str, new: &str) -> String {
        self.tool("edit", json!({"edits": [{"old": old, "new": new}]}))
    }

    fn end(mut self) {
        drop(self.to);
        assert!(self.server.wait().unwrap().success());
    }
}

/// An empty folder with the board in it.
fn board(test: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("ecad-serve-{test}-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("b.kicad_pcb");
    std::fs::write(&file, BOARD).unwrap();
    file
}

#[test]
fn speaks_the_protocol() {
    let file = board("protocol");
    let mut c = Client::new(&file);
    let a = c.ask("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}}));
    assert_eq!(a["result"]["protocolVersion"], "2025-06-18");
    assert!(a["result"]["instructions"].as_str().unwrap().ends_with("The board is b.kicad_pcb."));
    // A notification gets no answer, so the next one is that to the list.
    writeln!(c.to, r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#).unwrap();
    let a = c.ask("tools/list", json!({}));
    let names: Vec<&str> =
        a["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["guide", "run", "edit", "undo", "picture", "save", "reload"]);
    assert_eq!(c.ask("no/such", json!({}))["error"]["code"], -32601);
    assert_eq!(c.ask("tools/call", json!({"name": "fly"}))["error"]["code"], -32602);
    assert_eq!(c.line("{oops")["error"]["code"], -32700);
    let both = c.line(r#"[{"jsonrpc":"2.0","id":1,"method":"ping"},{"jsonrpc":"2.0","id":2,"method":"ping"}]"#);
    assert_eq!(both.as_array().unwrap().len(), 2);
    assert!(c.tool("guide", json!({})).contains("part("));
    c.end();
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
}

#[test]
fn works_on_a_board() {
    let file = board("work");
    let mut c = Client::new(&file);
    let place = "part(\"J1\").at";
    assert_eq!(c.edit("a", "b"), "error: there is no script to edit\n  fix: send one with run");
    assert_eq!(c.run("# Move\npart(\"J1\").at(20,10)"), "ok\nchanged, not saved yet");
    // An edit runs in place of the script, one with a mistake leaves what was there.
    assert_eq!(c.edit("20,10", "30,10"), "ok\nchanged, not saved yet");
    let a = c.edit("J1", "J2");
    assert!(a.starts_with("error: line 2: ") && a.ends_with("before this edit"), "{a}");
    assert!(c.edit("30", "40").starts_with("error: line 2: "));
    assert_eq!(c.edit("J2", "J1"), "ok\nchanged, not saved yet");
    assert!(c.edit("1", "2").contains("more than once"));
    assert_eq!(c.run(place), "part(\"J1\").at = [40,10]");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), BOARD);
    assert_eq!(c.tool("undo", json!({})), "took back: Move");
    assert_eq!(c.run(place), "part(\"J1\").at = [10,10]");
    assert_eq!(c.tool("undo", json!({})), "error: there is nothing to undo");

    c.run("part(\"J1\").at(50,10)");
    assert_eq!(c.tool("save", json!({"as": "c.kicad_pcb"})), "saved c.kicad_pcb");
    assert!(c.tool("save", json!({"as": "c.kicad_pcb"})).contains("exists already"));
    assert!(c.tool("save", json!({"as": "../c.kicad_pcb"})).contains("plain file name"));
    assert_eq!(c.tool("save", json!({})), "saved b.kicad_pcb");
    assert!(std::fs::read_to_string(&file).unwrap().contains("(at 50 200)"));
    // What another program saved is not lost.
    std::fs::write(&file, BOARD).unwrap();
    assert!(c.tool("save", json!({})).contains("changed by another program"));
    assert_eq!(c.tool("reload", json!({})), "read b.kicad_pcb again");
    assert_eq!(c.run(place), "part(\"J1\").at = [10,10]");
    c.end();
    std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
}

const PAGE: &str = r#"(kicad_sch (version 20250114) (generator "x") (uuid "a0") (paper "A4") (lib_symbols) MORE)"#;

/// A top sheet with another one below it.
fn sheets(test: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("ecad-serve-{test}-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let sheet = r#"(sheet (at 127 127) (size 25.4 12.7) (uuid "a1") (property "Sheetname" "Power" (at 0 0 0))
        (property "Sheetfile" "power.kicad_sch" (at 0 0 0)))"#;
    std::fs::write(folder.join("top.kicad_sch"), PAGE.replace("MORE", sheet)).unwrap();
    std::fs::write(folder.join("power.kicad_sch"), PAGE.replace("a0", "b0").replace("MORE", "")).unwrap();
    folder
}

#[test]
fn works_on_a_schematic() {
    let folder = sheets("sheets");
    let (top, power) = (folder.join("top.kicad_sch"), folder.join("power.kicad_sch"));
    let before = std::fs::read_to_string(&top).unwrap();
    let mut c = Client::new(&top);
    let a = c.ask("initialize", json!({}));
    assert!(a["result"]["instructions"].as_str().unwrap().ends_with("The schematic is top.kicad_sch."));
    assert!(c.tool("guide", json!({})).contains("on(\"Power\")"));
    assert_eq!(c.tool("save", json!({})), "nothing changed");
    assert_eq!(c.run("# Supply\non(\"Power\")\npower(\"GND\",[20,20])"), "ok\nchanged, not saved yet");
    assert_eq!(c.edit("[20,20]", "[20,30]"), "ok\nchanged, not saved yet");
    let places = "[p.at for p in sheet(\"Power\").labels]";
    assert!(c.run(places).starts_with("error: line 1: "));
    assert_eq!(c.run("sheet(\"Power\").box[1]>20"), "sheet(\"Power\").box[1]>20 = True");
    // Only the file that changed is written.
    assert_eq!(c.tool("save", json!({})), "saved power.kicad_sch");
    assert_eq!(std::fs::read_to_string(&top).unwrap(), before);
    assert!(std::fs::read_to_string(&power).unwrap().contains("\"power:GND\""));
    assert_eq!(c.tool("undo", json!({})), "took back: Supply");
    std::fs::write(&power, "(kicad_sch)").unwrap();
    assert!(c.tool("save", json!({})).starts_with("error: power.kicad_sch was changed by another program"));
    assert!(c.tool("save", json!({"as": "x.kicad_sch"})).contains("without as"));
    assert!(c.tool("picture", json!({"sheet": "Powr"})).starts_with("error: there is no sheet Powr"));
    c.end();
    std::fs::remove_dir_all(folder).unwrap();
}
