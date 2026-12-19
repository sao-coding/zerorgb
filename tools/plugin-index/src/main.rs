//! plugin-index: builds, signs and checks the zerorgb plugin store index (see
//! docs/plugin-store.md). Used by `.github/workflows/plugins-index.yml`.
//!
//! ```text
//! plugin-index build  --plugins plugins --out dist/plugins-index
//! plugin-index check  --index dist/plugins-index/index.json --previous prev/index.json
//! plugin-index sign   --index dist/plugins-index/index.json        # env: ZERORGB_INDEX_SIGNING_KEY[_PASSWORD]
//! plugin-index verify --index index.json [--sig index.json.minisig] [--pubkey <base64>]
//! plugin-index keygen --out keys                                    # env: ZERORGB_INDEX_SIGNING_KEY_PASSWORD
//! ```

mod validate;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use minisign::{KeyAlgorithm, KeyPair, SecretKeyBox};
use std::path::{Path, PathBuf};
use zerorgb_store::{
    build_full_index, check_version_bumps, index_to_bytes, parse_index, verify_signature,
    BuildOptions, StoreItem, DEFAULT_BASE_URL, INDEX_PUBKEY, PUBKEY_PLACEHOLDER,
};

const KEY_ENV: &str = "ZERORGB_INDEX_SIGNING_KEY";
const PASSWORD_ENV: &str = "ZERORGB_INDEX_SIGNING_KEY_PASSWORD";

#[derive(Parser)]
#[command(version, about = "zerorgb plugin store index tool")]
struct Args {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Package plugins, widgets, and designs into zips and write index.json next to them.
    Build {
        #[arg(long, default_value = "plugins")]
        plugins: PathBuf,
        /// Widgets directory (defaults to `widgets` when present).
        #[arg(long)]
        widgets: Option<PathBuf>,
        /// Designs directory (defaults to `designs` when present).
        #[arg(long)]
        designs: Option<PathBuf>,
        #[arg(long)]
        out: PathBuf,
        /// Directory URL the zips will be published under.
        #[arg(long, default_value = DEFAULT_BASE_URL)]
        base_url: String,
        /// RFC 3339 timestamp for `generated_at` (default: now).
        #[arg(long)]
        generated_at: Option<String>,
        /// `min_app_version` of packages that do not declare one (default: this workspace's version).
        #[arg(long, default_value = env!("CARGO_PKG_VERSION"))]
        default_min_app_version: String,
    },
    /// Validate widgets and designs (compile, render targets, size/path/license rules).
    Validate {
        #[arg(long, default_value = "widgets")]
        widgets: PathBuf,
        #[arg(long, default_value = "designs")]
        designs: PathBuf,
    },
    /// Fail when a plugin's files changed but its version did not, or when a version went back.
    Check {
        #[arg(long)]
        index: PathBuf,
        /// The previously published index.json (missing file = first publish, nothing to check).
        #[arg(long)]
        previous: PathBuf,
    },
    /// Write <index>.minisig. The secret key comes from the environment (a CI secret).
    Sign {
        #[arg(long)]
        index: PathBuf,
    },
    /// Verify an index (or raw file with `--raw`) against a public key (default: the key embedded in the app).
    Verify {
        #[arg(long)]
        index: PathBuf,
        #[arg(long)]
        sig: Option<PathBuf>,
        #[arg(long)]
        pubkey: Option<String>,
        #[arg(long)]
        raw: bool,
    },
    /// Generate an Ed25519 minisign key pair. Run it once, offline; never commit the secret key.
    Keygen {
        #[arg(long)]
        out: PathBuf,
    },
}

fn main() -> Result<()> {
    match Args::parse().cmd {
        Cmd::Build {
            plugins,
            widgets,
            designs,
            out,
            base_url,
            generated_at,
            default_min_app_version,
        } => build(
            &plugins,
            widgets.as_deref(),
            designs.as_deref(),
            &out,
            &base_url,
            generated_at,
            default_min_app_version,
        ),
        Cmd::Validate { widgets, designs } => {
            let w = widgets.is_dir().then_some(widgets.as_path());
            let d = designs.is_dir().then_some(designs.as_path());
            let previews = validate::validate_packages(w, d)?;
            println!("validation ok ({} generated previews)", previews.len());
            Ok(())
        }
        Cmd::Check { index, previous } => check(&index, &previous),
        Cmd::Sign { index } => sign(&index),
        Cmd::Verify {
            index,
            sig,
            pubkey,
            raw,
        } => verify(&index, sig, pubkey, raw),
        Cmd::Keygen { out } => keygen(&out),
    }
}

fn resolve_optional_dir(explicit: Option<&Path>, default_name: &str) -> Result<Option<PathBuf>> {
    if let Some(p) = explicit {
        if !p.is_dir() {
            bail!("directory not found: {}", p.display());
        }
        Ok(Some(p.to_path_buf()))
    } else {
        let d = Path::new(default_name);
        Ok(d.is_dir().then(|| d.to_path_buf()))
    }
}

fn build(
    plugins: &Path,
    widgets: Option<&Path>,
    designs: Option<&Path>,
    out: &Path,
    base_url: &str,
    generated_at: Option<String>,
    default_min_app_version: String,
) -> Result<()> {
    let widgets_dir = resolve_optional_dir(widgets, "widgets")?;
    let designs_dir = resolve_optional_dir(designs, "designs")?;
    let generated_at = generated_at
        .unwrap_or_else(|| chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    let extra_previews =
        validate::validate_packages(widgets_dir.as_deref(), designs_dir.as_deref())?;
    let built = build_full_index(
        Some(plugins),
        widgets_dir.as_deref(),
        designs_dir.as_deref(),
        &extra_previews,
        &BuildOptions {
            base_url: base_url.to_owned(),
            generated_at,
            default_min_app_version,
        },
    )?;
    std::fs::create_dir_all(out)?;
    for (name, bytes) in &built.zips {
        std::fs::write(out.join(name), bytes)?;
    }
    for (name, bytes) in &built.previews {
        std::fs::write(out.join(name), bytes)?;
    }
    std::fs::write(out.join("index.json"), index_to_bytes(&built.index))?;
    for p in &built.index.plugins {
        println!(
            "plugin {} {} {} bytes sha256 {}",
            p.id, p.version, p.size, p.sha256
        );
    }
    for item in &built.index.items {
        match item {
            StoreItem::Widget(w) => println!(
                "widget {} {} {} bytes sha256 {}",
                w.id, w.version, w.size, w.sha256
            ),
            StoreItem::Design(d) => println!(
                "design {} {} {} bytes sha256 {}",
                d.id, d.version, d.size, d.sha256
            ),
        }
    }
    println!(
        "{} plugin(s), {} item(s) -> {}",
        built.index.plugins.len(),
        built.index.items.len(),
        out.display()
    );
    Ok(())
}

fn check(index: &Path, previous: &Path) -> Result<()> {
    let cur = parse_index(&std::fs::read(index).with_context(|| index.display().to_string())?)?;
    if !previous.exists() {
        println!("no previous index: first publish, nothing to compare");
        return Ok(());
    }
    let prev = parse_index(&std::fs::read(previous)?)?;
    let errors = check_version_bumps(&prev, &cur);
    for e in &errors {
        eprintln!("error: {e}");
    }
    if !errors.is_empty() {
        bail!("{} package(s) violate the version rule", errors.len());
    }
    println!(
        "version bumps ok ({} plugins, {} items)",
        cur.plugins.len(),
        cur.items.len()
    );
    Ok(())
}

fn sign(index: &Path) -> Result<()> {
    let key_text = std::env::var(KEY_ENV).with_context(|| format!("{KEY_ENV} is not set"))?;
    let password = std::env::var(PASSWORD_ENV).ok().filter(|p| !p.is_empty());
    let boxed = SecretKeyBox::from_string(&key_text).context("secret key text")?;
    let sk = match password {
        Some(p) => boxed.into_secret_key(Some(p)),
        None => boxed.into_unencrypted_secret_key(),
    }
    .context("cannot decrypt the secret key (wrong password?)")?;
    let bytes = std::fs::read(index)?;
    let sig = minisign::sign(
        None,
        &sk,
        std::io::Cursor::new(&bytes),
        Some("zerorgb plugin index"),
        Some("signature from zerorgb plugin-index"),
    )?;
    let path = PathBuf::from(format!("{}.minisig", index.display()));
    std::fs::write(&path, sig.into_string())?;
    println!("signed -> {}", path.display());
    Ok(())
}

fn verify(index: &Path, sig: Option<PathBuf>, pubkey: Option<String>, raw: bool) -> Result<()> {
    let pubkey = pubkey.unwrap_or_else(|| INDEX_PUBKEY.to_owned());
    if pubkey == PUBKEY_PLACEHOLDER {
        bail!("the embedded public key is still the placeholder; pass --pubkey");
    }
    let sig_path = sig.unwrap_or_else(|| PathBuf::from(format!("{}.minisig", index.display())));
    let bytes = std::fs::read(index)?;
    let sig_text = std::fs::read_to_string(&sig_path)
        .with_context(|| format!("signature {}", sig_path.display()))?;
    verify_signature(&pubkey, &bytes, &sig_text)?;
    if !raw {
        parse_index(&bytes)?;
    }
    println!("signature ok");
    Ok(())
}

fn keygen(out: &Path) -> Result<()> {
    let password = std::env::var(PASSWORD_ENV)
        .ok()
        .filter(|p| !p.is_empty())
        .with_context(|| format!("set {PASSWORD_ENV} to the password that protects the key"))?;
    std::fs::create_dir_all(out)?;
    let sk_path = out.join("zerorgb-index.key");
    let pk_path = out.join("zerorgb-index.pub");
    if sk_path.exists() || pk_path.exists() {
        bail!(
            "{} already holds a key; refusing to overwrite",
            out.display()
        );
    }
    // Ed25519: the app verifies with minisign-verify, which does not read the SLH-DSA default.
    let kp = KeyPair::generate_encrypted_keypair(KeyAlgorithm::Ed25519, Some(password))?;
    std::fs::write(
        &sk_path,
        kp.sk
            .to_box(Some("zerorgb plugin index secret key"))?
            .to_string(),
    )?;
    std::fs::write(&pk_path, kp.pk.to_box()?.into_string())?;
    println!(
        "secret key: {}  (keep it OUT of the repository; CI secret {KEY_ENV})",
        sk_path.display()
    );
    println!("public key file: {}", pk_path.display());
    println!("public key (paste into INDEX_PUBKEY in crates/zerorgb-store/src/lib.rs):");
    println!("{}", kp.pk.to_base64());
    Ok(())
}
