//! HTML/CSS template rendering for zerorgb LCD screens (MiniJinja + Takumi).

pub mod context;
pub mod error;
pub mod examples;
#[cfg(feature = "engine")]
pub mod fonts;
pub mod protocol;
pub mod renderer;
pub mod widget;

pub use context::{
    CpuCtx, FanCtx, GpuCtx, NetCtx, NowCtx, RamCtx, ScreenCtx, SensorCtx, SensorInput,
    TemplateContext,
};
pub use error::{Diagnostic, DiagnosticKind, HtmlError, Result};
pub use examples::{example_widgets, load_example_widget, ExampleWidgetDef};
pub use image::RgbaImage;
pub use renderer::{
    analyze_css_animations, apply_round_mask, compute_data_key, encode_rgba_jpeg, encode_rgba_png,
    flatten_rgba_to_rgb, widget_referenced_sensors, AnimationPlan, UsedVars, MAX_HTML_FPS,
    MAX_HTML_OUTPUT_BYTES, MAX_PERIODIC_CYCLE_MS, RENDER_TIMEOUT, TEMPLATE_FUEL_LIMIT,
};
#[cfg(feature = "engine")]
pub use renderer::{preview_html_jpeg, HtmlRenderer};
pub use widget::{
    detect_zip_package_kind, detect_zip_package_kind_bytes, export_design_bundle,
    export_design_bundle_bytes, export_design_bundle_with_assets,
    export_design_bundle_with_assets_bytes, export_widget_package, export_widget_package_bytes,
    export_widget_zip, export_widget_zip_bytes, import_design_zip, import_design_zip_bytes,
    import_widget_zip, import_widget_zip_bytes, load_widget, resolve_asset_path, save_widget,
    validate_asset_url, validate_relative_path, validate_widget_id, ImportedDesign, ParamType,
    WidgetManifest, WidgetPackage, WidgetParam, WidgetSize, ZipPackageKind, MAX_DATA_URL_BYTES,
    MAX_WIDGET_ZIP_BYTES,
};

#[cfg(test)]
mod tests;
