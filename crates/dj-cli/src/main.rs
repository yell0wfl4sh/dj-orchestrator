use std::env;

use dj_adapters::StdoutAdapter;
use dj_core::deck::DeckId;
use dj_core::orchestrator::{DjOrchestrator, OrchestratorConfig};
use dj_core::planner::{EnergyCurve, HarmonicEnergySelector};
use dj_core::track::{CamelotKey, CamelotMode, CueKind, CuePoint, TrackId, TrackMetadata};
use dj_core::transition::TransitionStyle;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();

    match args.first().map(String::as_str) {
        None | Some("demo") => run_demo(),
        Some("--help" | "-h" | "help") => print_help(),
        Some(other) => {
            eprintln!("Unknown command: {other}\n");
            print_help();
            std::process::exit(1);
        }
    }
}

fn print_help() {
    println!("dj-orchestrator — Rust DJ set & deck orchestration engine");
    println!();
    println!("USAGE:");
    println!("  dj-orchestrator [COMMAND]");
    println!();
    println!("COMMANDS:");
    println!("  demo    Run a dry-run 4-track harmonic set simulation (default)");
    println!("  help    Show this help message");
}

fn run_demo() {
    println!("=== dj-orchestrator demo set ===");
    println!("Backend: StdoutAdapter (dry-run)");
    println!("Selector: HarmonicEnergySelector (Camelot + BPM + EnergyCurve)\n");

    let config = OrchestratorConfig {
        default_transition_style: TransitionStyle::EqSwap,
        default_transition_bars: 16,
        planned_set_tracks: 4,
        energy_curve: EnergyCurve::WarmUp {
            start: 0.45,
            peak: 0.90,
        },
    };

    let backend = StdoutAdapter::new();
    let selector = HarmonicEnergySelector::balanced();
    let mut orch = DjOrchestrator::two_deck(backend, selector, config);

    let sample_crate = build_sample_crate();
    orch.add_tracks(sample_crate);

    let opener = TrackId::new("trk-01");
    println!(">> Starting set on Deck A with '{opener}'");
    if let Err(err) = orch.start_set(DeckId::A, &opener) {
        eprintln!("Failed to start set: {err}");
        std::process::exit(1);
    }

    for step in 1..=3 {
        println!("\n>> Planning transition #{step}");
        match orch.plan_next_transition() {
            Ok(Some((candidate, plan))) => {
                println!(
                    "   Selected '{}' (score={:.2}, harmonic={:.2}, bpm={:.2}, energy={:.2})",
                    candidate.track_id,
                    candidate.total_score,
                    candidate.harmonic_score,
                    candidate.bpm_score,
                    candidate.energy_score
                );
                println!(
                    "   Plan: {} -> {} via {} ({} bars / {:.1}s @ {:.1} BPM)",
                    plan.from_deck,
                    plan.to_deck,
                    plan.style,
                    plan.duration_bars,
                    plan.duration_secs(),
                    plan.target_bpm
                );
                if let Err(err) = orch.execute_transition(plan) {
                    eprintln!("Transition failed: {err}");
                    std::process::exit(1);
                }
            }
            Ok(None) => {
                println!("   No remaining unplayed tracks in crate.");
                break;
            }
            Err(err) => {
                eprintln!("Planning failed: {err}");
                std::process::exit(1);
            }
        }
    }

    println!(
        "\n=== Set complete: {} tracks played, {} control commands emitted ===",
        orch.played_count(),
        orch.backend().command_count()
    );
}

fn build_sample_crate() -> Vec<TrackMetadata> {
    vec![
        TrackMetadata {
            id: TrackId::new("trk-01"),
            title: "Midnight Warmup".to_string(),
            artist: "Crate Alpha".to_string(),
            bpm: 122.0,
            key: CamelotKey::new(8, CamelotMode::A).expect("valid Camelot key"),
            energy: 0.45,
            duration_secs: 320.0,
            uri: "file:///crate/01_midnight_warmup.flac".to_string(),
            cues: vec![
                CuePoint::new("Intro", CueKind::Intro, 8.0),
                CuePoint::new("Mix Out", CueKind::MixOut, 260.0),
            ],
        },
        TrackMetadata {
            id: TrackId::new("trk-02"),
            title: "Velvet Pulse".to_string(),
            artist: "Crate Beta".to_string(),
            bpm: 124.0,
            key: CamelotKey::new(9, CamelotMode::A).expect("valid Camelot key"),
            energy: 0.62,
            duration_secs: 310.0,
            uri: "file:///crate/02_velvet_pulse.flac".to_string(),
            cues: vec![CuePoint::new("Intro", CueKind::Intro, 16.0)],
        },
        TrackMetadata {
            id: TrackId::new("trk-03"),
            title: "Solaris Lift".to_string(),
            artist: "Crate Gamma".to_string(),
            bpm: 126.0,
            key: CamelotKey::new(9, CamelotMode::B).expect("valid Camelot key"),
            energy: 0.78,
            duration_secs: 295.0,
            uri: "file:///crate/03_solaris_lift.flac".to_string(),
            cues: vec![CuePoint::new("Intro", CueKind::Intro, 8.0)],
        },
        TrackMetadata {
            id: TrackId::new("trk-04"),
            title: "Warehouse Peak".to_string(),
            artist: "Crate Delta".to_string(),
            bpm: 128.0,
            key: CamelotKey::new(10, CamelotMode::B).expect("valid Camelot key"),
            energy: 0.90,
            duration_secs: 340.0,
            uri: "file:///crate/04_warehouse_peak.flac".to_string(),
            cues: vec![CuePoint::new("Intro", CueKind::Intro, 4.0)],
        },
    ]
}
