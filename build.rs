// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

use cxx_qt_build::{CxxQtBuilder, QResource, QResources, QmlModule};

/// Folders of the headers of the KDE Frameworks without Rust bindings, which
/// `cpp/kdebridge.cpp` uses. `KService` only for its headers: those of KIO include them.
const KF6_INCLUDES: [&str; 21] = [
    "KIO",
    "KIOCore",
    "KIOGui",
    "KIOWidgets",
    "KService",
    "KCrash",
    "KConfig",
    "KConfigCore",
    "KConfigGui",
    "KConfigWidgets",
    "KCoreAddons",
    "KGlobalAccel",
    "KI18n",
    // KDE Frameworks 6.32 moved the headers of KI18nQml, such as KLocalizedQmlContext, out of
    // KI18n into a folder of their own; older versions keep them in KI18n.
    "KI18nQml",
    "KNotifications",
    "KNotifyConfig",
    "KStatusNotifierItem",
    "KWidgetsAddons",
    "KWindowSystem",
    "KXmlGui",
    "KColorScheme",
];

/// Their libraries, each once.
const KF6_LIBRARIES: [&str; 17] = [
    "KF6KIOCore",
    "KF6KIOGui",
    "KF6Crash",
    "KF6ConfigCore",
    "KF6ConfigGui",
    "KF6ConfigWidgets",
    "KF6CoreAddons",
    "KF6GlobalAccel",
    "KF6I18n",
    "KF6I18nQml",
    "KF6Notifications",
    "KF6NotifyConfig",
    "KF6StatusNotifierItem",
    "KF6WidgetsAddons",
    "KF6WindowSystem",
    "KF6XmlGui",
    "KF6ColorScheme",
];

/// The headers of Qt, from the qmake that cxx-qt builds with as well: `QMAKE`, or `qmake6` or
/// `qmake` on the path.
fn qt_headers() -> std::path::PathBuf {
    println!("cargo:rerun-if-env-changed=QMAKE");
    let qmakes =
        std::env::var("QMAKE").map_or_else(|_| vec!["qmake6".to_string(), "qmake".to_string()], |qmake| vec![qmake]);
    qmakes
        .iter()
        .filter_map(|qmake| {
            std::process::Command::new(qmake)
                .args(["-query", "QT_INSTALL_HEADERS"])
                .output()
                .ok()
        })
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .find(|headers| !headers.is_empty())
        .map_or_else(|| "/usr/include/qt6".into(), Into::into)
}

/// Where the KDE Frameworks are installed: `KUDARI_KF6_PREFIX`, which the build with `cmake`
/// sets to the one it found, else the first entry of `CMAKE_PREFIX_PATH` with them, as for
/// frameworks of one's own built with kde-builder, else `/usr`.
fn kf6_prefix() -> std::path::PathBuf {
    println!("cargo:rerun-if-env-changed=KUDARI_KF6_PREFIX");
    println!("cargo:rerun-if-env-changed=CMAKE_PREFIX_PATH");
    if let Some(prefix) = std::env::var_os("KUDARI_KF6_PREFIX").filter(|prefix| !prefix.is_empty()) {
        return prefix.into();
    }
    std::env::var_os("CMAKE_PREFIX_PATH")
        .and_then(|paths| std::env::split_paths(&paths).find(|prefix| prefix.join("include/KF6/KI18n").is_dir()))
        .unwrap_or_else(|| "/usr".into())
}

/// Whether a help text of `program` comes; its own name runs it.
fn runs(program: &str) -> bool {
    std::process::Command::new(program)
        .arg("--help")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok()
}

/// The linker that the program links with: the one `RUSTFLAGS` names, or else the one that
/// `qt-build-utils` of cxx-qt chooses, where the `ld` of the system is GNU `ld.bfd`: `lld`, `gold`
/// or `mold`, the first there is.
fn linker() -> Option<String> {
    let flags = std::env::var("CARGO_ENCODED_RUSTFLAGS").unwrap_or_default();
    if let Some(named) = flags.split('\x1f').find_map(|flag| flag.split_once("-fuse-ld=")) {
        return Some(named.1.to_string());
    }
    let help = std::process::Command::new("ld").arg("--help").output().ok()?;
    let help = String::from_utf8_lossy(&help.stdout);
    if !["symbolsrec", "verilog", "tekhex"]
        .iter()
        .any(|target| help.contains(target))
    {
        return None;
    }
    [("lld", "lld"), ("ld.gold", "gold"), ("mold", "mold")]
        .iter()
        .find(|(program, _)| runs(program))
        .map(|(_, name)| (*name).to_string())
}

/// Whether that linker packs relative relocations: gold, for one, does not know the option.
fn packs_relative_relocations() -> bool {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap_or_default()).join("relr-probe");
    let compiler = std::env::var("CC").unwrap_or_else(|_| "cc".to_string());
    let mut command = std::process::Command::new(compiler);
    if let Some(linker) = linker() {
        command.arg(format!("-fuse-ld={linker}"));
    }
    command
        .args(["-Wl,-z,pack-relative-relocs", "-x", "c", "-", "-o"])
        .arg(&out)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let Ok(mut child) = command.spawn() else {
        return false;
    };
    if let Some(mut input) = child.stdin.take() {
        use std::io::Write;
        let _ = input.write_all(b"int main(void) { return 0; }\n");
    }
    child.wait().is_ok_and(|status| status.success())
}

fn main() {
    println!("cargo:rerun-if-changed=cpp/kdebridge.cpp");
    println!("cargo:rerun-if-changed=cpp/kdebridge.h");

    let qml = [
        "qml/FirstRunDialog.qml",
        "qml/Main.qml",
        "qml/TabBar.qml",
        "qml/WindowButtons.qml",
    ];
    let mut module = QmlModule::new("io.github.marcjose.kudari");
    for file in qml {
        module = module.qml_file(file);
    }

    // The parts of the settings pages of kudari-qt, from Kirigami Addons: they import the
    // directory qrc:/qml/form, which each front end fills with its own.
    println!("cargo:rerun-if-changed=qml/form");
    let form = std::fs::read_dir("qml/form").map_or_default(|entries| {
        let mut files: Vec<_> = entries.filter_map(Result::ok).map(|entry| entry.path()).collect();
        files.sort();
        files
    });
    let test_hooks = std::env::var_os("CARGO_FEATURE_TEST_HOOKS").is_some();
    let qml_profile = std::env::var_os("CARGO_FEATURE_QML_PROFILE").is_some();
    let qt_headers = qt_headers();
    let kf6 = kf6_prefix();
    let mut builder = CxxQtBuilder::new_qml_module(module)
        .qrc_resources(QResources::new().resource(QResource::new().prefix("/").files(form)))
        .files(["src/kde.rs"])
        .qt_module("Quick")
        .qt_module("QuickControls2")
        .qt_module("Widgets")
        .qt_module("PrintSupport")
        .qt_module("DBus");
    if test_hooks {
        builder = builder.qt_module("Test");
    }
    // SAFETY: the closure only adds include paths, flags and the crate's own source file. It
    // changes none of the settings cxx-qt relies on for the generated code.
    let builder = unsafe {
        builder.cc_builder(|cc| {
            cc.include("cpp");
            cc.include(qt_headers.join("QtQmlIntegration"));
            cc.flag_if_supported("-Wno-unused-parameter");
            for include in KF6_INCLUDES {
                cc.include(kf6.join("include/KF6").join(include));
            }
            // Plasma's own, beside the frameworks: KWayland for the plasma shell, which
            // places the window when other windows may cover it, and Layer Shell Qt. The
            // include folder of the system the compiler knows; naming it would change the
            // order in which it searches the headers of C++.
            cc.include(kf6.join("include/KWayland"));
            if kf6 != std::path::Path::new("/usr") {
                cc.include(kf6.join("include"));
            }
            cc.file("cpp/kdebridge.cpp");
            if test_hooks {
                cc.define("RK_TEST_HOOKS", None);
                cc.define("QT_GUI_LIB", None);
            }
            if qml_profile {
                // qqmldebug.h then turns the debug service on, and only with -qmljsdebugger
                // does it listen.
                cc.define("QT_QML_DEBUG_NO_WARNING", None);
            }
        })
    };
    // The libraries of the same frameworks; those of the system are found anyway.
    if kf6 != std::path::Path::new("/usr") {
        for directory in ["lib", "lib64"]
            .map(|lib| kf6.join(lib))
            .iter()
            .filter(|directory| directory.is_dir())
        {
            println!("cargo:rustc-link-search=native={}", directory.display());
        }
    }
    for library in KF6_LIBRARIES {
        println!("cargo:rustc-link-lib={library}");
    }
    println!("cargo:rustc-link-lib=KWaylandClient");
    println!("cargo:rustc-link-lib=LayerShellQtInterface");
    // KIOWidgets registers the dialogs of KIO jobs when loaded; no symbol refers to it.
    println!("cargo:rustc-link-arg=-Wl,--no-as-needed,-lKF6KIOWidgets,--as-needed");
    // Relative relocations packed into a small table (DT_RELR, glibc 2.36): a smaller program
    // that the loader prepares faster. Where the linker cannot, the program links as before.
    println!("cargo:rerun-if-env-changed=CC");
    if packs_relative_relocations() {
        println!("cargo:rustc-link-arg-bins=-Wl,-z,pack-relative-relocs");
    } else {
        println!("cargo:warning=the linker cannot pack relative relocations; with lld it can");
    }
    builder.build();
}
