//! Probe alsa-lib and report to dependents whether the UMP API is present.
//!
//! ALSA's UMP sequencer API has **two** version floors, and they differ:
//!
//! - **1.2.10** — `snd_seq_ump_event_*`, `snd_seq_set_client_midi_version`,
//!   `snd_seq_set_client_ump_conversion`, the `snd_ump_block_info_*` getters.
//!   Everything the backend actually needs. Emits `DEP_ASOUND_ALSA_UMP=1`.
//! - **1.2.13** — `snd_seq_create_ump_endpoint` / `snd_seq_create_ump_block`,
//!   for *publishing* our own UMP endpoint rather than connecting to someone
//!   else's, and the `snd_ump_endpoint_info_set_*` / `snd_ump_block_info_set_*`
//!   setters it fills a record with. Sets this crate's `cfg(alsa_ump_create)` and
//!   emits `DEP_ASOUND_ALSA_UMP_CREATE=1`.
//!
//! # What a dependent reads
//!
//! The manifest's `links = "asound"` makes cargo hand each `cargo::metadata` key to the build
//! scripts of the crates that depend on this one directly, as `DEP_ASOUND_ALSA_UMP` and
//! `DEP_ASOUND_ALSA_UMP_CREATE` (set to `1` when present). A dependent that compiles its Linux
//! half only where this crate has items reads them and sets its own cfg; this crate is empty
//! without `alsa_ump`, so the keys are how the dependent learns that.
//!
//! # It degrades, it does not fail
//!
//! Ubuntu 22.04 ships alsa-lib 1.2.6.1, and CI installs whatever
//! `libasound2-dev` the runner has. A `panic!` here would break the build for
//! every such machine over a feature they may not use, so an old (or absent)
//! alsa-lib emits a `cargo::warning` and emits no metadata, and the dependent compiles the
//! same empty stub it gets on other targets.
//!
//! Deliberately **not** `dlopen` + weak symbols. That would turn a build-time
//! diagnosis into a runtime NULL deref on the MIDI thread.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    // This crate's own gate: the externs exist only when the probe succeeded,
    // so a missing alsa-lib means absent symbols, not a link error.
    println!("cargo::rustc-check-cfg=cfg(alsa_ump)");
    println!("cargo::rustc-check-cfg=cfg(alsa_ump_create)");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") {
        return;
    }
    // `cargo_metadata(false)`: the link directives are printed below, only for a version that has
    // the UMP API. The crate reads `PKG_CONFIG_*` and refuses a cross build with no sysroot.
    let library = match pkg_config::Config::new()
        .cargo_metadata(false)
        .probe("alsa")
    {
        Ok(library) => library,
        Err(err) => {
            println!(
                "cargo::warning=alsa-lib not found via pkg-config ({err}); building without the \
                 Linux MIDI backend. Install libasound2-dev >= 1.2.10 for native UMP."
            );
            return;
        }
    };
    let version = library.version.as_str();

    let Some((major, minor, patch)) = parse_version(version) else {
        println!("cargo::warning=could not parse alsa-lib version {version:?}; assuming too old");
        return;
    };

    if (major, minor, patch) < (1, 2, 10) {
        println!(
            "cargo::warning=alsa-lib {version} is older than 1.2.10, which is where the UMP \
             sequencer API landed; building without the Linux MIDI backend."
        );
        return;
    }

    println!("cargo::rustc-cfg=alsa_ump");
    for dir in &library.link_paths {
        println!("cargo::rustc-link-search=native={}", dir.display());
    }
    for lib in &library.libs {
        println!("cargo::rustc-link-lib={lib}");
    }
    println!("cargo::metadata=alsa_ump=1");

    if (major, minor, patch) >= (1, 2, 13) {
        println!("cargo::rustc-cfg=alsa_ump_create");
        println!("cargo::metadata=alsa_ump_create=1");
    } else {
        println!(
            "cargo::warning=alsa-lib {version} has the UMP sequencer API but not \
             snd_seq_create_ump_endpoint (1.2.13+); MIDI endpoints can be used but not \
             published."
        );
    }
}

/// `"1.2.14"` → `(1, 2, 14)`. A missing patch reads as 0, which is right:
/// "1.2" means 1.2.0, and that is below every floor here.
fn parse_version(v: &str) -> Option<(u32, u32, u32)> {
    let mut parts = v.split('.').map(|p| {
        p.chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse::<u32>()
            .unwrap_or(0)
    });
    Some((
        parts.next()?,
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    ))
}
