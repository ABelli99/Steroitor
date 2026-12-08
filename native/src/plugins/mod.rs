//! Plugin dei linguaggi: completamento, type-check e documentazione inline da un server esterno (tsserver per
//! JavaScript/TypeScript e Vue, jdtls per Java, clangd per C/C++, Dart per Flutter, kotlin-language-server per Android).
//! Ogni plugin e ogni opzione si accendono dalla pagina impostazioni e valgono subito; il server parte al primo file
//! che lo richiede (uno per build: tutti i moduli Maven o Gradle insieme) e si chiude quando non ha più file aperti o
//! il plugin si spegne. COBOL non ha server: controllo e indentazione sono in `cobol`. Spring e Lombok (`annotations`)
//! e le risorse Android (`android`) lavorano senza server accanto a quello del plugin.
//! `registry` dice cosa fa ogni plugin; `host` tiene i server e parla con l'editor.
mod android;
mod annotations;
mod cobol;
mod doc_popup;
mod host;
mod inline_html;
mod jvm_source;
mod navigation;
mod process;
mod protocol;
mod registry;
mod script_names;
mod servers;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::thread::LocalKey;

use crate::sci::*;
use crate::session::Settings;
use registry::{option, INDENT, SCRIPT_PLUGIN};

pub use host::{Host, CHECK_TIMER, COMPLETION_TIMER};
pub use navigation::Jump;
pub use process::WM_PLUGIN_EVENT;
pub use registry::PLUGINS;

/// Suggerimenti calcolati senza server: da dove sostituiscono il testo, le voci e se vanno insieme a quelle del server.
pub struct Local {
    pub start: usize,
    pub labels: Vec<String>,
    pub merge: bool,
}

fn extension(path: &Path) -> String {
    path.extension().map(|extension| extension.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Quanto letto dal disco per una cartella, finché i file non cambiano (`Host::files_changed` la svuota).
type DiskCache<T> = RefCell<HashMap<PathBuf, Rc<T>>>;

/// Il valore in cache per `key`, letto con `read` solo la prima volta.
fn from_disk<T>(cache: &'static LocalKey<DiskCache<T>>, key: &Path, read: impl FnOnce() -> T) -> Rc<T> {
    if let Some(hit) = cache.with_borrow(|map| map.get(key).cloned()) {
        return hit;
    }
    let value = Rc::new(read());
    cache.with_borrow_mut(|map| map.insert(key.to_path_buf(), Rc::clone(&value)));
    value
}

fn indent_unit(sci: &Sci) -> usize {
    match sci.call(SCI_GETINDENT, 0, 0) {
        0 => sci.call(SCI_GETTABWIDTH, 0, 0),
        unit => unit,
    }
    .max(1) as usize
}

/// Indentazione della riga a sole spazi (COBOL va a colonne), con il cursore all'inizio del testo.
fn indent_with_spaces(sci: &Sci, line: usize, columns: usize) {
    let tabs = sci.call(SCI_GETUSETABS, 0, 0) as usize;
    sci.call(SCI_SETUSETABS, 0, 0);
    sci.call(SCI_SETLINEINDENTATION, line, columns as isize);
    sci.call(SCI_SETUSETABS, tabs, 0);
}

/// Colonna della riga nuova dopo Invio quando la decide il plugin (COBOL); None per l'indentazione normale.
pub fn new_line_column(sci: &Sci, settings: &Settings, path: Option<&Path>, line: usize, unit: usize) -> Option<usize> {
    option(settings, path, INDENT)?;
    Some(cobol::new_line_column(&sci.text(), line, unit))
}

/// Tab e Shift+Tab nei file COBOL a formato fisso: alle colonne 8, 12, 16… false se li gestisce Scintilla
/// (formato libero, più cursori, selezione).
pub fn tab(sci: &Sci, settings: &Settings, path: Option<&Path>, back: bool) -> bool {
    let caret = sci.call(SCI_GETCURRENTPOS, 0, 0) as usize;
    if option(settings, path, INDENT).is_none() || sci.call(SCI_GETSELECTIONS, 0, 0) > 1 || sci.call(SCI_GETANCHOR, 0, 0) as usize != caret {
        return false;
    }
    let line = sci.call(SCI_LINEFROMPOSITION, caret, 0).max(0) as usize;
    let column = sci.call(SCI_GETCOLUMN, caret, 0).max(0) as usize;
    let Some(stop) = cobol::tab_stop(&sci.text(), column, false) else { return false };
    if !back {
        sci.call_str(SCI_REPLACESEL, 0, &" ".repeat(stop - column));
        return true;
    }
    // Shift+Tab sposta la riga solo con il cursore nell'indentazione.
    if caret > sci.call(SCI_GETLINEINDENTPOSITION, line, 0) as usize {
        return false;
    }
    let indentation = sci.call(SCI_GETLINEINDENTATION, line, 0).max(0) as usize;
    let target = cobol::tab_stop("", indentation, true).unwrap_or(0);
    sci.call(SCI_BEGINUNDOACTION, 0, 0);
    indent_with_spaces(sci, line, target);
    sci.call(SCI_GOTOPOS, sci.call(SCI_GETLINEINDENTPOSITION, line, 0) as usize, 0);
    sci.call(SCI_ENDUNDOACTION, 0, 0);
    true
}

/// END-IF, ELSE, WHEN… appena scritti da soli sulla riga: la riga va alla colonna del loro IF, EVALUATE…
fn realign_closer(sci: &Sci) {
    let caret = sci.call(SCI_GETCURRENTPOS, 0, 0) as usize;
    let line = sci.call(SCI_LINEFROMPOSITION, caret, 0).max(0) as usize;
    let start = sci.call(SCI_POSITIONFROMLINE, line, 0) as usize;
    let text = sci.line(line);
    let Some((before, after)) = text.split_at_checked(caret - start) else { return };
    // Con numeri di sequenza o altro testo sulla riga, `word` non è una parola sola e closer_column non risponde.
    let word = before.trim().to_ascii_uppercase();
    if !after.trim().is_empty() {
        return;
    }
    let Some(column) = cobol::closer_column(&sci.text(), line, &word, indent_unit(sci)) else { return };
    if sci.call(SCI_GETLINEINDENTATION, line, 0) as usize == column {
        return;
    }
    sci.call(SCI_BEGINUNDOACTION, 0, 0);
    indent_with_spaces(sci, line, column);
    sci.call(SCI_GOTOPOS, sci.call(SCI_GETLINEINDENTPOSITION, line, 0) as usize + word.len(), 0);
    sci.call(SCI_ENDUNDOACTION, 0, 0);
}

/// Ctrl+click e Ctrl+B senza server: nei file del plugin JavaScript/TypeScript e negli HTML, con il plugin attivo.
fn navigable<'a>(settings: &Settings, path: Option<&'a Path>) -> Option<&'a Path> {
    let path = path?;
    let extension = extension(path);
    let script = &PLUGINS[SCRIPT_PLUGIN];
    (settings.plugin_enabled(script.id) && (script.handles(&extension) || extension == "html" || extension == "htm")).then_some(path)
}

/// Il simbolo da sottolineare sotto il mouse con Ctrl premuto.
pub fn link_at(settings: &Settings, path: Option<&Path>, text: &str, position: usize) -> Option<std::ops::Range<usize>> {
    navigable(settings, path)?;
    navigation::target_at(text, position).map(|(range, _)| range)
}

/// Dove porta il simbolo in `position`; None se non si trova (si prova con il server o nel file).
pub fn jump(settings: &Settings, path: Option<&Path>, text: &str, position: usize) -> Option<Jump> {
    let path = navigable(settings, path)?;
    navigation::jump(path, text, position, &servers::script_root(path))
}

/// (riga, colonna UTF-16) dell'offset in byte, come le vogliono i server.
pub fn position_of(text: &str, offset: usize) -> (usize, usize) {
    let offset = offset.min(text.len());
    let before = text.get(..offset).unwrap_or(text);
    let line_start = before.rfind('\n').map_or(0, |index| index + 1);
    (before.matches('\n').count(), before[line_start..].encode_utf16().count())
}

/// Offset in byte di (riga, colonna UTF-16), fermandosi a fine riga.
pub fn offset_of(text: &str, (line, column): (usize, usize)) -> usize {
    let mut start = 0;
    for _ in 0..line {
        match text[start..].find('\n') {
            Some(index) => start += index + 1,
            None => return text.len(),
        }
    }
    let end = text[start..].find('\n').map_or(text.len(), |index| start + index);
    let mut units = 0;
    for (index, ch) in text[start..end].char_indices() {
        if units >= column {
            return start + index;
        }
        units += ch.len_utf16();
    }
    end
}

fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

const DECLARATIONS: [&str; 17] = ["function", "class", "interface", "type", "enum", "const", "let", "var", "def", "fn", "struct", "trait", "record", "namespace", "module", "mod", "macro_rules!"];

/// Offset della dichiarazione di `word` nel testo, senza server: la prima occorrenza preceduta da una parola come
/// `function`, `class`, `const`, `def`, `fn`; altrimenti la prima occorrenza del nome.
pub fn local_declaration(text: &str, word: &str) -> Option<usize> {
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_' || ch == '$';
    let occurrences: Vec<usize> = text
        .match_indices(word)
        .map(|(index, _)| index)
        .filter(|&index| !text[..index].ends_with(is_word) && !text[index + word.len()..].starts_with(is_word))
        .collect();
    let declared = occurrences.iter().copied().find(|&index| {
        let before = text[..index].trim_end();
        let previous = &before[before.rfind(|ch: char| !(is_word(ch) || ch == '!')).map_or(0, |at| at + 1)..];
        DECLARATIONS.contains(&previous)
    });
    declared.or_else(|| occurrences.first().copied())
}

#[cfg(test)]
mod tests {
    use super::*;
    use process::{Incoming, Process, Queue};
    use protocol::{Origin, Protocol, Reply, Server};
    use std::sync::Arc;

    #[test]
    fn reads_from_disk_once_until_files_change() {
        thread_local! {
            static CACHE: DiskCache<usize> = RefCell::default();
        }
        let reads = std::cell::Cell::new(0);
        let read = || {
            reads.set(reads.get() + 1);
            reads.get()
        };
        assert_eq!(*from_disk(&CACHE, Path::new("a"), read), 1);
        assert_eq!(*from_disk(&CACHE, Path::new("a"), read), 1);
        CACHE.with_borrow_mut(HashMap::clear);
        assert_eq!(*from_disk(&CACHE, Path::new("a"), read), 2);
    }

    #[test]
    fn converts_offsets_and_utf16_positions() {
        let text = "ab\r\nàé😀x\nlast";
        let x = text.find('x').unwrap();
        assert_eq!(position_of(text, x), (1, 4));
        assert_eq!(offset_of(text, (1, 4)), x);
        assert_eq!(offset_of(text, (1, 99)), text.find("\nlast").unwrap());
        assert_eq!(offset_of(text, (9, 0)), text.len());
        assert_eq!(position_of(text, text.len()), (2, 4));
    }


    /// Server vero: completamento, documentazione e diagnostica. `cargo test -- --ignored real_server`.
    /// Con `STEROITOR_REAL_BASE` il progetto di prova nasce in quella cartella (per Vue: con package.json e node_modules).
    fn real_server(plugin: usize, file: &str, source: &str, caret: &str, wanted: &str) {
        real_server_with(plugin, &[], file, source, caret, wanted);
    }

    /// Come `real_server`, con altri file del progetto (relativi alla sua cartella).
    fn real_server_with(plugin: usize, files: &[(&str, &str)], file: &str, source: &str, caret: &str, wanted: &str) {
        let base = std::env::var_os("STEROITOR_REAL_BASE").map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = base.join(format!("steroitor-real-{}-{}", PLUGINS[plugin].id, std::process::id()));
        let path = dir.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, source).unwrap();
        for (name, content) in files {
            std::fs::write(dir.join(name), content).unwrap();
        }
        if PLUGINS[plugin].id == "java" && !dir.join("pom.xml").exists() {
            let pom ="<project xmlns=\"http://maven.apache.org/POM/4.0.0\"><modelVersion>4.0.0</modelVersion><groupId>x</groupId><artifactId>x</artifactId><version>1</version>\
                <properties><maven.compiler.release>17</maven.compiler.release></properties></project>";
            std::fs::write(dir.join("pom.xml"), pom).unwrap();
        }
        let spec = PLUGINS[plugin].server.as_ref().unwrap();
        let root = (spec.root)(&path);
        let command = (spec.command)(&root, Some(&dir.with_extension("data"))).unwrap();
        let queue: Queue = Arc::default();
        let process = Process::spawn(command, 1, Arc::clone(&queue), std::ptr::null_mut()).unwrap();
        let mut server = Server::new(spec.protocol, process, &root, PLUGINS[plugin].language_id);
        server.sync(&path, source);
        server.check(&path);
        let origin = Origin { path: path.clone(), position: position_of(source, source.find(caret).unwrap() + caret.len()) };
        server.completion(1, &origin, Some('.'));
        let (mut items, mut diagnostics, mut doc) = (None, None, None);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(180);
        while std::time::Instant::now() < deadline && (items.is_none() || diagnostics.is_none() || doc.is_none()) {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let incoming = std::mem::take(&mut *queue.lock().unwrap());
            for message in incoming {
                let Incoming::Message(_, value) = message else { panic!("server chiuso") };
                match server.receive(&value) {
                    // jdtls risponde vuoto finché non ha importato il progetto: si richiede.
                    Some(Reply::Completions { items: list, .. }) => match list.iter().find(|item| item.insert == wanted) {
                        Some(item) => {
                            // Come nell'app: la documentazione della voce, se c'è; altrimenti si chiede al server.
                            match &item.doc {
                                Some(text) => doc = Some(text.clone()),
                                None => server.item_doc(2, &origin, item),
                            }
                            items = Some(list);
                        }
                        None => {
                            std::thread::sleep(std::time::Duration::from_millis(500));
                            server.completion(1, &origin, Some('.'));
                        }
                    },
                    Some(Reply::Doc(_, text)) => doc = Some(text),
                    Some(Reply::Diagnostics { list, .. }) if !list.is_empty() => diagnostics = Some(list),
                    _ => {}
                }
            }
        }
        server.kill();
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(dir.with_extension("data"));
        eprintln!("doc: {doc:?}\ndiagnostics: {diagnostics:?}");
        assert!(items.is_some_and(|items| !items.is_empty()));
        assert!(doc.is_some_and(|doc| !doc.is_empty()));
        assert!(diagnostics.is_some_and(|list| list.iter().any(|diagnostic| diagnostic.error)));
    }

    #[test]
    #[ignore]
    fn real_server_tsserver_definition() {
        let dir = std::env::temp_dir().join(format!("steroitor-definition-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.ts");
        let source = "export const label = 'x';\nconsole.log(label);\n";
        std::fs::write(&path, source).unwrap();
        let queue: Queue = Arc::default();
        let process = Process::spawn(servers::tsserver(&dir).unwrap(), 1, Arc::clone(&queue), std::ptr::null_mut()).unwrap();
        let mut server = Server::new(Protocol::TsServer, process, &dir, "typescript");
        server.sync(&path, source);
        server.definition(1, &Origin { path: path.clone(), position: position_of(source, source.rfind("label").unwrap() + 2) });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let mut found = None;
        while found.is_none() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(100));
            for message in std::mem::take(&mut *queue.lock().unwrap()) {
                if let Incoming::Message(_, value) = message {
                    if let Some(Reply::Definition(_, location)) = server.receive(&value) {
                        found = Some(location);
                    }
                }
            }
        }
        server.kill();
        let _ = std::fs::remove_dir_all(&dir);
        let (file, position) = found.flatten().expect("definizione");
        assert_eq!(file.file_name().unwrap(), "a.ts");
        assert_eq!(position, (0, 13));
    }

    #[test]
    #[ignore]
    fn real_server_tsserver() {
        real_server(0, "a.ts", "const label: string = 'x';\nconst n: number = label;\nlabel.", "label.", "trim");
    }

    #[test]
    #[ignore]
    fn real_server_jdtls() {
        real_server(1, "src/main/java/Main.java", "public class Main {\n  void f() {\n    String s = \"x\";\n    int n = s;\n    s.tr\n  }\n}\n", "s.tr", "trim");
    }

    #[test]
    #[ignore]
    fn real_server_clangd() {
        let source = "#include <string>\n/// Somma due interi.\nint add(int a, int b) { return a + b; }\nint main() {\n  int n = \"x\";\n  std::string s;\n  s.si\n}\n";
        real_server(2, "main.cpp", source, "s.si", "size");
    }

    #[test]
    #[ignore]
    fn real_server_dart() {
        real_server(4, "lib/main.dart", "void main() {\n  String s = 'x';\n  int n = s;\n  s.tr\n}\n", "s.tr", "trim");
    }

    #[test]
    #[ignore]
    fn real_server_kotlin() {
        // Senza build Gradle il server cerca la libreria standard nelle cache di Maven e Gradle: qui gliela dà kls-classpath.
        let lib = servers::locate_kotlin().expect("kotlin-language-server").join("lib");
        let stdlib = std::fs::read_dir(&lib).unwrap().flatten().map(|entry| entry.path()).find(|path| path.file_name().is_some_and(|name| name.to_string_lossy().starts_with("kotlin-stdlib-2"))).unwrap();
        let script = format!("@echo {}", stdlib.display());
        real_server_with(5, &[("kls-classpath.bat", &script)], "Main.kt", "fun main() {\n    val s: String = \"x\"\n    val n: Int = s\n    s.tr\n}\n", "s.tr", "trim");
    }

    #[test]
    #[ignore]
    fn real_server_vue() {
        let source = "<script setup lang=\"ts\">\nconst label: string = 'x';\nconst n: number = label;\nlabel.tr\n</script>\n<template><p>{{ label }}</p></template>\n";
        real_server(6, "App.vue", source, "label.tr", "trim");
    }

    /// jdtls con Lombok come agente: i getter generati da @Data si completano. Lombok entra nel progetto come
    /// dipendenza `system`, dal jar dell'estensione Java di VS Code, così Maven non scarica nulla.
    #[test]
    #[ignore]
    fn real_server_jdtls_lombok() {
        let extension = servers::vscode_java_extension().expect("estensione Java di VS Code");
        let jar = std::fs::read_dir(extension.join("lombok")).unwrap().flatten().map(|entry| entry.path()).find(|path| path.extension().is_some_and(|extension| extension == "jar")).unwrap();
        let pom = format!(
            "<project xmlns=\"http://maven.apache.org/POM/4.0.0\"><modelVersion>4.0.0</modelVersion><groupId>x</groupId><artifactId>x</artifactId><version>1</version>\
             <properties><maven.compiler.release>17</maven.compiler.release></properties><dependencies><dependency><groupId>org.projectlombok</groupId>\
             <artifactId>lombok</artifactId><version>1</version><scope>system</scope><systemPath>{}</systemPath></dependency></dependencies></project>",
            jar.display()
        );
        let source = "import lombok.Data;\n@Data\npublic class Main {\n  private String name;\n  void f() {\n    int n = getName();\n    this.getNa\n  }\n}\n";
        real_server_with(1, &[("pom.xml", &pom)], "src/main/java/Main.java", source, "this.getNa", "getName");
    }

    #[test]
    fn finds_local_declarations() {
        let text = "call(total);\nconst total = 1;\nfunction run() {}\nrun();";
        assert_eq!(local_declaration(text, "total"), text.find("total ="));
        assert_eq!(local_declaration(text, "run"), text.find("run()"));
        assert_eq!(local_declaration("x = subtotal; total", "total"), Some(14));
        assert_eq!(local_declaration("nothing", "missing"), None);
    }
}
