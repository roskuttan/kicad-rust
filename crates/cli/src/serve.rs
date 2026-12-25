//! A server for language models that speaks the Model Context Protocol over standard input and
//! output: one JSON-RPC message per line. It answers one request after another.

use crate::{Outcome, draw};
use ecad_board::Board;
use ecad_geom::{MM, Pt, pt, round};
use ecad_render::{Renderer, View, look};
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Newest first. A client that asks for another one gets the newest.
const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const INSTRUCTIONS: &str = "Works on a printed circuit board by short scripts. Call `guide` once \
before writing the first script. `run` runs a script; each is one step that `undo` takes back, and \
one with a mistake changes nothing. To correct or tune the last script, send only the changed pieces \
with `edit`. Look at the result with `picture`. The file changes only with `save`.";

/// Pixels across a picture.
const WIDTH: u32 = 1400;

/// What a tool answers: its content, or what went wrong and how to go on.
type Answer = Result<Value, String>;

/// `ecad serve BOARD`
pub fn run(file: &str) -> Outcome {
    let mut server = Server::open(Path::new(file))?;
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str(&line) {
            Ok(Value::Array(all)) => {
                let answers: Vec<Value> = all.iter().filter_map(|m| server.message(m)).collect();
                if !answers.is_empty() {
                    say(&answers.into())?;
                }
            }
            Ok(m) => server.message(&m).map_or(Ok(()), |a| say(&a))?,
            Err(_) => say(&error(Value::Null, -32700, "this is not JSON"))?,
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn say(m: &Value) -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{m}")?;
    out.flush()
}

fn error(id: Value, code: i32, why: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": why}})
}

fn text(t: &str) -> Value {
    json!({"type": "text", "text": t.trim_end()})
}

fn tools() -> Value {
    let tool = |name: &str, what: &str, properties: Value, required: Value| {
        let input = json!({"type": "object", "properties": properties, "required": required});
        json!({"name": name, "description": what, "inputSchema": input})
    };
    let string = |what: &str| json!({"type": "string", "description": what});
    let number = |what: &str| json!({"type": "number", "description": what});
    let piece = json!({"type": "object", "required": ["old", "new"], "properties": {
        "old": string("text that occurs exactly once in the script"),
        "new": string("what replaces it"),
    }});
    json!([
        tool("guide", "How to write the scripts. Read it once before the first script.", json!({}), json!([])),
        tool(
            "run",
            "Runs a script on the board and returns what it prints, or its mistakes with their lines and how to fix them.",
            json!({"script": string("the script")}),
            json!(["script"]),
        ),
        tool(
            "edit",
            "Changes the script that was sent last and runs it again, in place of what it did before.",
            json!({"edits": {"type": "array", "items": piece}}),
            json!(["edits"]),
        ),
        tool("undo", "Takes back the last script that changed the board.", json!({}), json!([])),
        tool(
            "picture",
            "A picture of the board: all of it, or the part around x and y.",
            json!({
                "x": number("the middle, in mm as in scripts"),
                "y": number("the middle, in mm as in scripts"),
                "width": number("how many mm to show from left to right, 20 without it"),
                "back": {"type": "boolean", "description": "seen from the back"},
            }),
            json!([]),
        ),
        tool(
            "save",
            "Writes the board to its file.",
            json!({"as": string("a new file name in the same folder, to leave the board's own file as it is")}),
            json!([]),
        ),
        tool("reload", "Reads the file again. Changes that were not saved are lost.", json!({}), json!([])),
    ])
}

/// The script that was sent last.
struct Last {
    text: String,
    /// The board has what it did, or what an earlier wording of it did.
    done: bool,
}

struct Server {
    file: PathBuf,
    /// What the file held when it was read or written.
    on_disk: String,
    board: Board,
    last: Option<Last>,
    renderer: Option<Renderer>,
}

impl Server {
    fn open(file: &Path) -> Result<Server, String> {
        let (board, on_disk) = read(file)?;
        Ok(Server { file: file.to_owned(), on_disk, board, last: None, renderer: None })
    }

    /// The answer to a message, if it wants one.
    fn message(&mut self, m: &Value) -> Option<Value> {
        let id = m.get("id").filter(|i| !i.is_null()).cloned();
        let Some(method) = m["method"].as_str() else {
            // An answer to a request; this server makes none.
            let is_answer = m.get("result").is_some() || m.get("error").is_some();
            let why = "this is not a request";
            return (!is_answer).then(|| error(id.unwrap_or_default(), -32600, why));
        };
        let id = id?;
        let params = &m["params"];
        let result = match method {
            "initialize" => {
                let asked = params["protocolVersion"].as_str().unwrap_or_default();
                let version = VERSIONS.into_iter().find(|v| *v == asked).unwrap_or(VERSIONS[0]);
                json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "ecad", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": format!("{INSTRUCTIONS} The board is {}.", name(&self.file)),
                })
            }
            "ping" => json!({}),
            "tools/list" => json!({"tools": tools()}),
            "tools/call" => {
                let tool = params["name"].as_str().unwrap_or_default();
                match self.call(tool, &params["arguments"]) {
                    Some(Ok(content)) => json!({"content": [content], "isError": false}),
                    Some(Err(why)) => json!({"content": [text(&why)], "isError": true}),
                    None => return Some(error(id, -32602, &format!("there is no tool '{tool}'"))),
                }
            }
            _ => return Some(error(id, -32601, &format!("there is no method {method}"))),
        };
        Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
    }

    fn call(&mut self, tool: &str, arguments: &Value) -> Option<Answer> {
        Some(match tool {
            "guide" => Ok(text(ecad_script::GUIDE)),
            "run" => match arguments["script"].as_str() {
                Some(s) => {
                    self.last = Some(Last { text: s.to_owned(), done: false });
                    self.run_last()
                }
                None => Err("run needs the script".to_owned()),
            },
            "edit" => self.edit(&arguments["edits"]),
            "undo" => self.undo(),
            "picture" => self.picture(arguments),
            "save" => self.save(&arguments["as"]),
            "reload" => self.reload(),
            _ => return None,
        })
    }

    fn run_last(&mut self) -> Answer {
        let Some(last) = &mut self.last else { return Err("there is no script yet".to_owned()) };
        let took_back = last.done && self.board.undo().is_some();
        let answer = ecad_script::run(&mut self.board, &last.text, &[]);
        if !answer.ok {
            // A script with a mistake changes nothing, so what its earlier wording did comes back.
            if took_back {
                self.board.redo();
                return Err(format!("{}the board has what the script did before this edit", answer.text));
            }
            return Err(answer.text);
        }
        last.done = answer.changed;
        let note = if answer.changed { "changed, not saved yet" } else { "" };
        Ok(text(&format!("{}{note}", answer.text)))
    }

    fn edit(&mut self, edits: &Value) -> Answer {
        let Some(last) = &mut self.last else {
            return Err("there is no script to edit\n  fix: send one with run".to_owned());
        };
        let Some(edits) = edits.as_array().filter(|e| !e.is_empty()) else {
            return Err("edits must be a list of {old,new}".to_owned());
        };
        let mut script = last.text.clone();
        for (i, e) in edits.iter().enumerate() {
            let n = i + 1;
            let (Some(old), Some(new)) = (e["old"].as_str(), e["new"].as_str()) else {
                return Err(format!("edit {n} needs old and new"));
            };
            match script.matches(old).count() {
                1 if !old.is_empty() => script = script.replacen(old, new, 1),
                0 => return Err(format!("edit {n}: the last script does not have this text\n  fix: copy it exactly, or send the script again with run")),
                _ => return Err(format!("edit {n}: the text occurs more than once\n  fix: give more of the text around it")),
            }
        }
        last.text = script;
        self.run_last()
    }

    fn undo(&mut self) -> Answer {
        let label = self.board.undo().ok_or("there is nothing to undo")?;
        if let Some(last) = &mut self.last {
            last.done = false;
        }
        Ok(text(&format!("took back: {label}")))
    }

    fn picture(&mut self, arguments: &Value) -> Answer {
        let number = |k: &str| arguments[k].as_f64().filter(|v| v.is_finite());
        let scene = ecad_scene::build(&self.board);
        let mut view = match (number("x"), number("y")) {
            (Some(x), Some(y)) => {
                let width = number("width").unwrap_or(20.0).clamp(0.1, 2000.0);
                View {
                    center: in_file(ecad_script::origin(&self.board), x, y),
                    scale: WIDTH as f64 / (width * MM as f64),
                    flipped: false,
                    width: WIDTH,
                    height: WIDTH * 5 / 8,
                    thinnest: 1.0,
                }
            }
            (None, None) => {
                let (w, h) = scene.bounds.size();
                let height = WIDTH as f64 * h.max(1) as f64 / w.max(1) as f64;
                let mut view = View::fit(scene.bounds, WIDTH, (height as u32).clamp(200, WIDTH));
                view.thinnest = 1.0;
                view
            }
            _ => return Err("picture needs both x and y, or neither".to_owned()),
        };
        view.flipped = arguments["back"].as_bool().unwrap_or(false);
        let cannot = |e: &dyn std::fmt::Display| format!("cannot draw here: {e}");
        if self.renderer.is_none() {
            self.renderer = Some(Renderer::headless().map_err(|e| cannot(&e))?.0);
        }
        let Some(renderer) = &mut self.renderer else { return Err("cannot draw here".to_owned()) };
        let model = renderer.upload(&scene);
        let paints = look::layers(&scene, view.flipped);
        let pixels =
            renderer.image(&model, &view, look::BACKGROUND, &paints).map_err(|e| cannot(&e))?;
        let png = draw::png(&pixels, view.width, view.height).map_err(|e| cannot(&e))?;
        Ok(json!({"type": "image", "data": base64(&png), "mimeType": "image/png"}))
    }

    fn save(&mut self, other: &Value) -> Answer {
        let new = self.board.doc.write(Default::default());
        if let Some(other) = other.as_str() {
            let is_plain = Path::new(other).file_name().is_some_and(|n| n == other)
                && !other.contains(['/', '\\', ':'])
                && other.ends_with(".kicad_pcb");
            if !is_plain {
                return Err("as must be a plain file name that ends in .kicad_pcb".to_owned());
            }
            let file = self.file.with_file_name(other);
            if file.exists() {
                return Err(format!("{other} exists already\n  fix: use another name"));
            }
            write(&file, &new).map_err(|e| format!("cannot write {other}: {e}"))?;
            return Ok(text(&format!("saved {other}")));
        }
        let name = name(&self.file);
        // Somebody else, such as KiCad, may have saved the file in the meantime.
        if std::fs::read_to_string(&self.file).is_ok_and(|now| now != self.on_disk) {
            return Err(format!(
                "{name} was changed by another program since it was read here\n  fix: save as another file, or reload and run the scripts again"
            ));
        }
        write(&self.file, &new).map_err(|e| format!("cannot write {name}: {e}"))?;
        self.on_disk = new;
        Ok(text(&format!("saved {name}")))
    }

    fn reload(&mut self) -> Answer {
        (self.board, self.on_disk) = read(&self.file)?;
        self.last = None;
        Ok(text(&format!("read {} again", name(&self.file))))
    }
}

fn read(file: &Path) -> Result<(Board, String), String> {
    let cannot = |e: &dyn std::fmt::Display| format!("{}: {e}", file.display());
    let on_disk = std::fs::read_to_string(file).map_err(|e| cannot(&e))?;
    let board = Board::open(file).map_err(|e| cannot(&e))?;
    Ok((board, on_disk))
}

/// Replaces a file in one step, so that a failure half way leaves the old one.
fn write(file: &Path, text: &str) -> std::io::Result<()> {
    let new = file.with_file_name(format!(".{}.{}.new", name(file), std::process::id()));
    let put = || {
        std::fs::write(&new, text)?;
        if let Ok(m) = std::fs::metadata(file) {
            std::fs::set_permissions(&new, m.permissions())?;
        }
        std::fs::rename(&new, file)
    };
    let done = put();
    if done.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    done
}

fn name(file: &Path) -> String {
    file.file_name().unwrap_or(file.as_os_str()).to_string_lossy().into_owned()
}

/// From the millimetres of scripts, with y up, to the place in the file.
fn in_file(origin: Pt, x: f64, y: f64) -> Pt {
    let nm = |mm: f64| round(mm.clamp(-2000.0, 2000.0) * MM as f64);
    pt(origin.x.saturating_add(nm(x)), origin.y.saturating_sub(nm(y)))
}

fn base64(data: &[u8]) -> String {
    const SIGNS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for three in data.chunks(3) {
        let n = three.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - three.len()));
        for k in 0..4 {
            let sign = SIGNS[(n >> (18 - 6 * k) & 63) as usize] as char;
            out.push(if k <= three.len() { sign } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_fills_up_the_end() {
        let all: Vec<String> = ["", "f", "fo", "foo", "foob"].map(|s| super::base64(s.as_bytes())).into();
        assert_eq!(all, ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg=="]);
    }
}
