//! Il registro dei plugin: cosa fanno, le loro opzioni, come trovano e avviano il server e i controlli senza server.
//! Un linguaggio nuovo è una voce di `PLUGINS`.
use std::path::{Path, PathBuf};
use std::process::Command;

use super::protocol::{Diagnostic, Protocol};
use super::{android, annotations, cobol, extension, servers, Local};
use crate::session::Settings;

/// Il plugin JavaScript/TypeScript: Ctrl+click senza server e colori dei nomi valgono per i suoi file.
pub(super) const SCRIPT_PLUGIN: usize = 0;

/// Come un plugin trova e avvia il suo server.
pub(super) struct ServerSpec {
    pub protocol: Protocol,
    pub name: &'static str,
    /// La cartella del progetto del file: un server per progetto.
    pub root: fn(&Path) -> PathBuf,
    /// Il comando per la cartella del progetto; jdtls tiene il suo workspace nella cartella dei dati dell'app.
    pub command: fn(&Path, Option<&Path>) -> Result<Command, String>,
}

pub struct Plugin {
    pub id: &'static str,
    pub name: &'static str,
    /// Cosa serve per farlo funzionare, mostrato nella pagina impostazioni.
    pub requires: &'static str,
    pub version: &'static str,
    pub description: &'static str,
    /// Nome del linguaggio ed estensioni dei suoi file.
    pub languages: &'static [(&'static str, &'static [&'static str])],
    /// Id dell'opzione in `pluginOptions`, etichetta e descrizione, nell'ordine della pagina impostazioni.
    pub options: &'static [(&'static str, &'static str, &'static str)],
    /// None: il plugin lavora senza server.
    pub(super) server: Option<ServerSpec>,
    pub(super) language_id: &'static str,
}

pub static PLUGINS: [Plugin; 7] = [
    Plugin {
        id: "javascript",
        name: "JavaScript / TypeScript",
        requires: "tsserver con Node.js, da npm globale, da VS Code o, se mancano, dal progetto",
        version: "1.0.0",
        description: "Completamento, errori di tipo, documentazione e Vai alla dichiarazione con tsserver; HTML inline di React e Angular colorato.",
        languages: &[("JavaScript", &["js", "mjs", "cjs"]), ("JavaScript JSX", &["jsx"]), ("TypeScript", &["ts", "mts", "cts"]), ("TypeScript JSX", &["tsx"])],
        options: &SCRIPT_OPTIONS,
        server: Some(ServerSpec { protocol: Protocol::TsServer, name: "tsserver", root: servers::script_root, command: |root, _| servers::tsserver(root) }),
        language_id: "typescript",
    },
    Plugin {
        id: "java",
        name: "Java",
        requires: "jdtls dall'estensione Java di VS Code o da JDTLS_HOME; 0,3–1 GB di RAM. Lombok dall'estensione o da LOMBOK_JAR",
        version: "1.2.0",
        description: "Completamento, errori, documentazione e Vai alla dichiarazione con jdtls (con Lombok). Annotazioni di Spring e Lombok completate e controllate anche senza server.",
        languages: &[("Java", &["java"])],
        options: &JAVA_OPTIONS,
        server: Some(ServerSpec { protocol: Protocol::Lsp, name: "jdtls", root: servers::java_root, command: |root, data_dir| servers::jdtls(root, data_dir.ok_or("APPDATA non impostata")?) }),
        language_id: "java",
    },
    Plugin {
        id: "c",
        name: "C / C++",
        requires: "clangd da LLVM, da Visual Studio (componente Clang), dall'estensione clangd di VS Code, dal PATH o da CLANGD_PATH; per i progetti con più file un compile_commands.json o un compile_flags.txt",
        version: "1.0.0",
        description: "Completamento, errori, documentazione e Vai alla dichiarazione con clangd. Disattivato, resta l'evidenziazione.",
        languages: &[("C", &["c", "h"]), ("C++", &["cc", "cpp", "cxx", "hpp", "hh", "hxx"])],
        options: &SERVER_OPTIONS,
        server: Some(ServerSpec { protocol: Protocol::Lsp, name: "clangd", root: servers::c_root, command: |root, _| servers::clangd(root) }),
        language_id: "cpp",
    },
    Plugin {
        id: "cobol",
        name: "COBOL",
        requires: "nessun programma esterno: il controllo è interno e non è un compilatore",
        version: "1.1.0",
        description: "Controllo del sorgente con i tipi dalle PIC e i copybook accanto al file, indentazione per aree A e B. Formato fisso; libero con >>SOURCE FORMAT FREE.",
        languages: &[("COBOL", &["cbl", "cob", "cpy"])],
        options: &COBOL_OPTIONS,
        server: None,
        language_id: "cobol",
    },
    Plugin {
        id: "flutter",
        name: "Flutter / Dart",
        requires: "Flutter (o il Dart SDK) dal PATH, da FLUTTER_ROOT o da DART_SDK; per i pacchetti un `flutter pub get`",
        version: "1.0.0",
        description: "Completamento (anche dei widget), errori, documentazione e Vai alla dichiarazione con l'analysis server di Dart. Disattivato, resta l'evidenziazione.",
        languages: &[("Dart", &["dart"])],
        options: &SERVER_OPTIONS,
        server: Some(ServerSpec { protocol: Protocol::Lsp, name: "dart language-server", root: servers::dart_root, command: |root, _| servers::dart(root) }),
        language_id: "dart",
    },
    Plugin {
        id: "android",
        name: "Android / Kotlin",
        requires: "kotlin-language-server (github.com/fwcd/kotlin-language-server) nel PATH o in KOTLIN_LANGUAGE_SERVER, con Java 11 o più recente; le risorse non chiedono nulla",
        version: "1.0.0",
        description: "Kotlin con kotlin-language-server. Risorse Android (R.string.x, @drawable/y) completate e controllate in Kotlin, Java e XML, senza server.",
        languages: &[("Kotlin", &["kt", "kts"])],
        options: &ANDROID_OPTIONS,
        server: Some(ServerSpec { protocol: Protocol::Lsp, name: "kotlin-language-server", root: servers::java_root, command: |root, _| servers::kotlin(root) }),
        language_id: "kotlin",
    },
    Plugin {
        id: "vue",
        name: "Vue",
        requires: "tsserver con Node.js e il plugin @vue/typescript-plugin: da npm globale (@vue/language-server), dall'estensione Vue di VS Code o, se mancano, dal progetto",
        version: "1.0.0",
        description: "Completamento, errori di tipo, documentazione e Vai alla dichiarazione nei componenti .vue (script e template) con tsserver e il plugin Vue.",
        languages: &[("Vue", &["vue"])],
        options: &SERVER_OPTIONS,
        server: Some(ServerSpec { protocol: Protocol::TsServer, name: "tsserver", root: servers::script_root, command: |root, _| servers::vue_tsserver(root) }),
        language_id: "vue",
    },
];

/// Le opzioni che usano il server del plugin. `typeCheck` è la stessa chiave della 1.x.
const SERVER_OPTIONS: [(&str, &str, &str); 3] = [
    ("completion", "Completamento", "Suggerimenti del language server mentre scrivi; Ctrl+Spazio li chiede."),
    ("typeCheck", "Type-check", "Errori e avvisi del language server sottolineati nel file aperto."),
    ("docs", "Documentazione inline", "Firma e documentazione del simbolo sotto il mouse."),
];
/// JavaScript/TypeScript ha in più l'HTML inline, colorato senza server.
const SCRIPT_OPTIONS: [(&str, &str, &str); 5] = [
    SERVER_OPTIONS[0],
    SERVER_OPTIONS[1],
    SERVER_OPTIONS[2],
    (REACT, "HTML inline React (JSX)", "Colora i tag JSX nei file .jsx e .tsx; senza server."),
    (ANGULAR, "HTML inline Angular (template)", "Colora l'HTML nei template inline dei componenti Angular; senza server."),
];
const COBOL_OPTIONS: [(&str, &str, &str); 2] = [
    (TYPE_CHECK, "Controllo del sorgente", "Colonne del formato fisso, DIVISION, IF/EVALUATE/SEARCH/PERFORM chiusi, paragrafi e dati non dichiarati (anche nei copybook), tipi dalle PIC: VALUE, aritmetica, MOVE, SET … TO TRUE."),
    (INDENT, "Indentazione COBOL", "Invio nell'area A o B giusta, Tab alle colonne 8, 12, 16…, END-IF, ELSE e WHEN riallineati mentre li scrivi; sempre spazi."),
];
/// Java ha in più Spring e Lombok, senza server.
const JAVA_OPTIONS: [(&str, &str, &str); 5] = [
    SERVER_OPTIONS[0],
    SERVER_OPTIONS[1],
    SERVER_OPTIONS[2],
    (SPRING, "Spring", "Senza server: nomi e attributi delle annotazioni e proprietà di @Value(\"${…}\") nel completamento; controllo di @Value, path variable, @Transactional e @Async su metodi private, @Bean, @Autowired sui campi."),
    (LOMBOK, "Lombok", "Senza server: nomi e attributi delle annotazioni nel completamento; controllo delle combinazioni che non compilano (@Builder con @NoArgsConstructor, campi final, @Data su interfacce ed enum, log già dichiarato)."),
];
/// Android ha in più le risorse, senza server.
const ANDROID_OPTIONS: [(&str, &str, &str); 4] = [
    SERVER_OPTIONS[0],
    SERVER_OPTIONS[1],
    SERVER_OPTIONS[2],
    (RESOURCES, "Risorse Android", "Senza server: R.<tipo>.<nome> in Kotlin e Java e @<tipo>/<nome> negli XML completati e controllati con le risorse di tutti i moduli; stili e attributi non si controllano perché vengono spesso dalle librerie."),
];
const SPRING: &str = "spring";
pub(super) const LOMBOK: &str = "lombok";
const RESOURCES: &str = "resources";
/// Slot della diagnostica calcolata senza server; 0 e 1 sono del server (sintassi e semantica per tsserver).
pub(super) const LOCAL_SLOT: usize = 2;
pub(super) const INDENT: &str = "indent";
pub(super) const COMPLETION: &str = SERVER_OPTIONS[0].0;
pub(super) const TYPE_CHECK: &str = SERVER_OPTIONS[1].0;
pub(super) const DOCS: &str = SERVER_OPTIONS[2].0;
pub(super) const REACT: &str = "reactInline";
pub(super) const ANGULAR: &str = "angularInline";

pub(super) fn plugin_for(path: &Path) -> Option<usize> {
    let extension = extension(path);
    PLUGINS.iter().position(|plugin| plugin.handles(&extension))
}

impl Plugin {
    /// Opzione accesa: un'opzione mai toccata è spenta se accende un server, accesa se il plugin non ne ha.
    pub fn option_on(&self, settings: &Settings, option: &str) -> bool {
        settings.plugin_option(self.id, option, self.server.is_none())
    }

    /// Il plugin è quello dei file con questa estensione (minuscola).
    pub(super) fn handles(&self, extension: &str) -> bool {
        self.languages.iter().any(|(_, extensions)| extensions.contains(&extension))
    }
}

fn plugin_option(settings: &Settings, id: &str, option: &str) -> bool {
    PLUGINS.iter().find(|plugin| plugin.id == id).is_some_and(|plugin| settings.plugin_enabled(id) && plugin.option_on(settings, option))
}

/// Spring e Lombok accesi, per un file Java.
pub(super) fn java_frameworks(settings: &Settings, path: &Path) -> Option<(bool, bool)> {
    if extension(path) != "java" {
        return None;
    }
    let (spring, lombok) = (plugin_option(settings, "java", SPRING), plugin_option(settings, "java", LOMBOK));
    (spring || lombok).then_some((spring, lombok))
}

/// Il progetto Android del file, se le risorse sono accese e il file è Kotlin, Java o XML di un modulo Android.
pub(super) fn android_project(settings: &Settings, path: &Path) -> Option<PathBuf> {
    plugin_option(settings, "android", RESOURCES).then(|| android::project(path)).flatten()
}

pub(super) fn local_completions(settings: &Settings, path: &Path, text: &str, caret: usize) -> Option<Local> {
    if let Some((spring, lombok)) = java_frameworks(settings, path) {
        if let Some(local) = annotations::completions(text, caret, spring, lombok, || (*annotations::properties(&servers::java_module(path))).clone()) {
            return Some(local);
        }
    }
    let project = android_project(settings, path)?;
    android::completions(text, caret, extension(path) == "xml", || (*android::index(&project)).clone())
}

/// Controllo del plugin senza server (COBOL).
pub(super) fn own_check(settings: &Settings, path: &Path) -> bool {
    option(settings, Some(path), TYPE_CHECK).is_some_and(|plugin| PLUGINS[plugin].server.is_none())
}

pub(super) fn local_checks(settings: &Settings, path: &Path) -> bool {
    own_check(settings, path) || java_frameworks(settings, path).is_some() || android_project(settings, path).is_some()
}

/// I problemi trovati senza server; None se nessun controllo senza server vale per il file.
pub(super) fn local_diagnostics(settings: &Settings, path: &Path, text: &str) -> Option<Vec<Diagnostic>> {
    let mut list = Vec::new();
    let mut checked = false;
    if own_check(settings, path) {
        checked = true;
        list.extend(cobol::check(text, path.parent()));
    }
    if let Some((spring, lombok)) = java_frameworks(settings, path) {
        checked = true;
        let properties = spring.then(|| annotations::properties(&servers::java_module(path)));
        list.extend(annotations::check(text, spring, lombok, properties.as_deref().and_then(Option::as_deref)));
    }
    if let Some(project) = android_project(settings, path) {
        checked = true;
        list.extend(android::check(text, extension(path) == "xml", &android::index(&project)));
    }
    checked.then_some(list)
}

/// Quali slot della diagnostica mostrare: quelli del server con il type-check acceso, quello locale con un controllo
/// senza server acceso.
pub(super) fn visible_slots(settings: &Settings, path: &Path) -> [bool; 3] {
    let server = option(settings, Some(path), TYPE_CHECK).is_some_and(|plugin| PLUGINS[plugin].server.is_some());
    [server, server, local_checks(settings, path)]
}

pub(super) fn wants_server(settings: &Settings, plugin: usize) -> bool {
    let definition = &PLUGINS[plugin];
    definition.server.is_some() && settings.plugin_enabled(definition.id) && SERVER_OPTIONS.iter().any(|(option, _, _)| definition.option_on(settings, option))
}

pub(super) fn option(settings: &Settings, path: Option<&Path>, option: &str) -> Option<usize> {
    let plugin = plugin_for(path?)?;
    (settings.plugin_enabled(PLUGINS[plugin].id) && PLUGINS[plugin].option_on(settings, option)).then_some(plugin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_plugin_is_javascript() {
        assert_eq!(PLUGINS[SCRIPT_PLUGIN].id, "javascript");
    }

    #[test]
    fn finds_the_plugin_by_extension() {
        assert_eq!(plugin_for(Path::new("a/B.TSX")).map(|index| PLUGINS[index].id), Some("javascript"));
        assert_eq!(plugin_for(Path::new("Main.java")).map(|index| PLUGINS[index].id), Some("java"));
        assert_eq!(plugin_for(Path::new("PAYROLL.CBL")).map(|index| PLUGINS[index].id), Some("cobol"));
        assert_eq!(plugin_for(Path::new("src/main.c")).map(|index| PLUGINS[index].id), Some("c"));
        assert_eq!(plugin_for(Path::new("Widget.HPP")).map(|index| PLUGINS[index].id), Some("c"));
        assert_eq!(plugin_for(Path::new("lib/main.dart")).map(|index| PLUGINS[index].id), Some("flutter"));
        assert_eq!(plugin_for(Path::new("MainActivity.kt")).map(|index| PLUGINS[index].id), Some("android"));
        assert_eq!(plugin_for(Path::new("App.vue")).map(|index| PLUGINS[index].id), Some("vue"));
        assert!(plugin_for(Path::new("x.rs")).is_none());
        assert!(plugin_for(Path::new("res/layout/main.xml")).is_none());
    }

    #[test]
    fn options_need_the_plugin_enabled() {
        let mut settings = Settings::default();
        let path = Some(Path::new("a.ts"));
        assert!(option(&settings, path, COMPLETION).is_none());
        settings.plugin_options.entry("javascript".into()).or_default().insert(COMPLETION.into(), true);
        assert!(option(&settings, path, COMPLETION).is_some());
        assert!(wants_server(&settings, 0) && !wants_server(&settings, 1));
        settings.disabled_plugins.push("javascript".into());
        assert!(option(&settings, path, COMPLETION).is_none());
    }

    #[test]
    fn local_checks_follow_the_options() {
        let mut settings = Settings::default();
        let java = Path::new("A.java");
        assert!(java_frameworks(&settings, java).is_none() && !local_checks(&settings, java));
        settings.plugin_options.entry("java".into()).or_default().insert(LOMBOK.into(), true);
        assert_eq!(java_frameworks(&settings, java), Some((false, true)));
        assert_eq!(visible_slots(&settings, java), [false, false, true]);
        let text = "import lombok.Data;\n@Data interface I {}\n";
        assert_eq!(local_diagnostics(&settings, java, text).map(|list| list.len()), Some(1));
        assert!(local_diagnostics(&settings, Path::new("a.ts"), text).is_none());
        assert!(own_check(&settings, Path::new("A.CBL")), "COBOL controlla senza server di default");
    }
}
