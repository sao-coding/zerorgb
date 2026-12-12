//! gpu-ene-probe: read-only probe of the ENE RGB controller on an ASUS NVIDIA GPU that is in the
//! asus-ene-gpu plugin's match table. See `docs/hardware/gpu-ene-probe.md`.

use clap::Parser;
use gpu_ene_probe::gpus::{fmt_ids, ids_of, parse_pci_arg, render_listing, render_summary, select};
use gpu_ene_probe::{
    probe, render_report, GpuSource, I2cBus, PciIds, ProbeOptions, ReadOnlyGuard, SimEne,
    TargetCard, Trace, Txn, FULL_PROBE_TRANSACTIONS,
};
use zerorgb_nvapi_i2c::NvApi;

#[derive(Parser)]
#[command(
    version,
    about = "Read-only probe for the ENE RGB controller on ASUS NVIDIA GPUs (NvAPI I2C). \
             Without --pci it only lists the GPUs (no I2C traffic)."
)]
struct Args {
    /// GPU to probe, as vid:pid:subvid:subpid in hex (e.g. 10de:2f04:1043:89f2), as printed by the
    /// default listing. Must be present and in the plugin's match table.
    #[arg(long, value_name = "VID:PID:SUBVID:SUBPID", value_parser = parse_pci_arg)]
    pci: Option<[u16; 4]>,
    /// Do not call NvAPI: print every call and bus transaction the probe would issue,
    /// against a simulated controller (placeholder values).
    #[arg(long)]
    dry_run: bool,
    /// Print every I2C transaction as it happens (always on with --dry-run).
    #[arg(long)]
    trace: bool,
    /// Stop after the presence + signature reads: no writes of any kind.
    #[arg(long)]
    signature_only: bool,
}

const EXIT_PASS: i32 = 0;
const EXIT_GATE_FAIL: i32 = 1;
const EXIT_ENV_FAIL: i32 = 2;

fn main() {
    let args = Args::parse();
    println!("gpu-ene-probe {} (READ-ONLY)", env!("CARGO_PKG_VERSION"));
    if !args.dry_run && args.pci.is_none() && (args.trace || args.signature_only) {
        println!("--trace / --signature-only need --pci (without it the tool only lists GPUs)");
        std::process::exit(EXIT_ENV_FAIL);
    }
    println!(
        "Mode: {}{}",
        match (args.dry_run, args.pci) {
            (true, _) => "DRY RUN (no NvAPI calls)",
            (false, Some(_)) => "LIVE (NvAPI), probe",
            (false, None) => "LIVE (NvAPI), list only (no I2C traffic)",
        },
        if args.signature_only {
            ", --signature-only (zero writes)"
        } else {
            ""
        }
    );
    let opts = ProbeOptions {
        signature_only: args.signature_only,
    };
    let code = if args.dry_run {
        dry_run(&args, &opts)
    } else {
        live(&args, &opts)
    };
    std::process::exit(code);
}

fn run_probe<B: I2cBus>(
    bus: B,
    ids: [u16; 4],
    card: Option<&TargetCard>,
    live_trace: bool,
    opts: &ProbeOptions,
) -> i32 {
    let hook = move |n: usize, t: &Txn| {
        if live_trace {
            println!("    #{n:03} {t}");
        }
    };
    let mut bus = ReadOnlyGuard::new(Trace::with_hook(bus, hook));
    let report = probe(&mut bus, opts);
    let log = &bus.inner().log;
    let writes = log.iter().filter(|t| t.is_write()).count();
    println!(
        "  Bus transactions: {} total, {} read(s), {} write(s) (every write = ENE address select, cmd 0x00); full probe = {}",
        log.len(),
        log.len() - writes,
        writes,
        FULL_PROBE_TRANSACTIONS
    );
    if !live_trace {
        if let Some(last) = log.last().filter(|t| !t.is_ok()) {
            println!("  Last transaction: #{:03} {last}", log.len());
        }
    }
    print!("{}", render_report(&report));
    print!("{}", render_summary(&report, ids, card));
    if report.passed() {
        EXIT_PASS
    } else {
        EXIT_GATE_FAIL
    }
}

fn live(args: &Args, opts: &ProbeOptions) -> i32 {
    let api = match NvApi::load() {
        Ok(a) => a,
        Err(e) => {
            println!("[FAIL] NvAPI load/initialise: {e}");
            return EXIT_ENV_FAIL;
        }
    };
    println!("[PASS] NvAPI loaded and initialised");
    let gpus = match GpuSource::gpus(&api) {
        Ok(g) => g,
        Err(e) => {
            println!("[FAIL] GPU enumeration: {e}");
            return EXIT_ENV_FAIL;
        }
    };
    println!("NVIDIA GPUs: {}", gpus.len());
    print!("{}", render_listing(&gpus));
    let Some(ids) = args.pci else {
        println!("List only: no I2C traffic was issued. Pick one with --pci <ids> to probe it.");
        return EXIT_PASS;
    };
    let chosen = match select(&gpus, ids) {
        Ok(c) => c,
        Err(e) => {
            println!("RESULT: FAIL: {e}; no I2C traffic issued");
            return EXIT_GATE_FAIL;
        }
    };
    let mut code = EXIT_PASS;
    for (g, t) in chosen {
        println!(
            "Probing GPU #{} ({}): port {}, 7-bit address 0x{:02X} (8-bit 0x{:02X})",
            g.index,
            t.name,
            t.port,
            t.address,
            t.address << 1
        );
        let dev = match GpuSource::open(&api, g.index, t.port, t.address) {
            Ok(d) => d,
            Err(e) => {
                println!("  [FAIL] cannot bind I2C device: {e}");
                code = EXIT_ENV_FAIL;
                continue;
            }
        };
        code = code.max(run_probe(dev, ids, Some(t), args.trace, opts));
    }
    code
}

fn dry_run(args: &Args, opts: &ProbeOptions) -> i32 {
    println!("Would load nvapi64.dll and resolve via nvapi_QueryInterface:");
    for (id, name) in [
        (0x0150_E828u32, "NvAPI_Initialize"),
        (0xD22B_DD7E, "NvAPI_Unload"),
        (0xE5AC_921F, "NvAPI_EnumPhysicalGPUs"),
        (0x2DDF_B66E, "NvAPI_GPU_GetPCIIdentifiers"),
        (0x4D7B_0709, "NvAPI_I2CReadEx"),
        (0x283A_C65A, "NvAPI_I2CWriteEx"),
    ] {
        println!("  0x{id:08X} {name}");
    }
    println!("Would call NvAPI_Initialize, NvAPI_EnumPhysicalGPUs, then NvAPI_GPU_GetPCIIdentifiers per GPU.");
    let ids = args.pci.unwrap_or([0x10DE, 0x2C05, 0x1043, 0x8A37]);
    println!("Simulating one GPU with ids {}:", fmt_ids(ids));
    let pci = PciIds {
        vendor: ids[0],
        device: ids[1],
        subsys_vendor: ids[2],
        subsys_device: ids[3],
        revision: 0xA1,
    };
    let listing = [gpu_ene_probe::GpuInfo {
        index: 0,
        pci: Ok(pci),
    }];
    print!("{}", render_listing(&listing));
    let chosen = match select(&listing, ids_of(&pci)) {
        Ok(c) => c,
        Err(e) => {
            println!("RESULT: FAIL: {e}");
            return EXIT_GATE_FAIL;
        }
    };
    let t = chosen[0].1;
    println!(
        "Each transaction below = one NvAPI_I2CReadEx/WriteEx call: NV_I2C_INFO_V3 version 0x00030040, \
         port {} (port-id-set 1), is-DDC 0, display mask 0, device address 0x{:02X}, speed 0xFFFF / default.",
        t.port,
        t.address << 1
    );
    println!("SIMULATED controller (placeholder version AUMA0-E6K5-0107, 4 LEDs, other registers zero; NOT real data):");
    let mut sim = SimEne::new("AUMA0-E6K5-0107");
    sim.set(
        gpu_ene_probe::REG_CONFIG + gpu_ene_probe::LED_COUNT_OFFSET as u16,
        &[4],
    );
    run_probe(sim, ids, Some(t), true, opts)
}
