//! On-demand HTML/CSS widget renderer sidecar (`zerorgb-html-renderer`).
//!
//! Reads length-prefixed [`RendererRequest`] frames from stdin and writes
//! [`RendererResponse`] frames (with raw RGBA pixels in the binary payload) to stdout.

use std::collections::{HashMap, VecDeque};
use std::io::{self, BufReader, BufWriter};
use zerorgb_html::protocol::{
    read_frame, write_frame, RendererRequest, RendererResponse, PROTOCOL_VERSION,
};
use zerorgb_html::{AnimationPlan, HtmlRenderer, ScreenCtx};

const MAX_LOADED_WIDGETS: usize = 64;

struct State {
    next_handle: u64,
    widgets: HashMap<u64, HtmlRenderer>,
    order: VecDeque<u64>,
}

impl State {
    fn new() -> Self {
        Self {
            next_handle: 1,
            widgets: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn insert(&mut self, renderer: HtmlRenderer) -> u64 {
        if self.widgets.len() >= MAX_LOADED_WIDGETS {
            if let Some(oldest) = self.order.pop_front() {
                self.widgets.remove(&oldest);
            }
        }
        let handle = self.next_handle;
        self.next_handle += 1;
        self.widgets.insert(handle, renderer);
        self.order.push_back(handle);
        handle
    }
}

fn handle_request(state: &mut State, req: RendererRequest) -> (RendererResponse, Vec<u8>, bool) {
    match req {
        RendererRequest::Hello { protocol_version } => {
            if protocol_version != PROTOCOL_VERSION {
                return (
                    RendererResponse::Error {
                        code: "protocol_mismatch".into(),
                        message: format!(
                            "protocol version {protocol_version} != {PROTOCOL_VERSION}"
                        ),
                        line: None,
                    },
                    Vec::new(),
                    false,
                );
            }
            (
                RendererResponse::HelloAck {
                    protocol_version: PROTOCOL_VERSION,
                    renderer_version: env!("CARGO_PKG_VERSION").to_owned(),
                },
                Vec::new(),
                false,
            )
        }
        RendererRequest::LoadWidget {
            widget,
            width,
            height,
            round,
            fps,
        } => {
            let screen = ScreenCtx {
                width: width.max(1),
                height: height.max(1),
                round,
            };
            match HtmlRenderer::new(*widget, screen, fps) {
                Ok(renderer) => {
                    let used_vars = renderer.used_vars().clone();
                    let animation_plan = renderer.animation_plan();
                    let effective_fps = renderer.effective_fps();
                    let handle = state.insert(renderer);
                    (
                        RendererResponse::LoadWidgetAck {
                            handle,
                            used_vars,
                            animation_plan,
                            effective_fps,
                        },
                        Vec::new(),
                        false,
                    )
                }
                Err(e) => (
                    RendererResponse::Error {
                        code: "load_error".into(),
                        message: e.to_string(),
                        line: e.line(),
                    },
                    Vec::new(),
                    false,
                ),
            }
        }
        RendererRequest::Render {
            handle,
            ctx,
            t_ms,
            width,
            height,
        } => {
            let Some(renderer) = state.widgets.get_mut(&handle) else {
                return (
                    RendererResponse::Error {
                        code: "unknown_handle".into(),
                        message: format!("unknown widget handle {handle}"),
                        line: None,
                    },
                    Vec::new(),
                    false,
                );
            };
            renderer.set_viewport(width, height);
            match renderer.render_rgba(&ctx, t_ms) {
                Ok(rgba) => {
                    let w = rgba.width();
                    let h = rgba.height();
                    let resp = RendererResponse::RenderAck {
                        width: w,
                        height: h,
                        render_ms: renderer.measured_render_ms().unwrap_or(0.0),
                        animation_plan: renderer.animation_plan(),
                        diagnostics: renderer.diagnostics().to_vec(),
                    };
                    (resp, rgba.into_raw(), false)
                }
                Err(e) => (
                    RendererResponse::Error {
                        code: "render_error".into(),
                        message: e.to_string(),
                        line: e.line(),
                    },
                    Vec::new(),
                    false,
                ),
            }
        }
        RendererRequest::Check {
            widget,
            ctx,
            t_ms,
            fps,
        } => match HtmlRenderer::new(*widget, ctx.screen.clone(), fps) {
            Ok(mut renderer) => {
                let plan = renderer.animation_plan();
                match renderer.render_rgba(&ctx, t_ms) {
                    Ok(rgba) => {
                        let w = rgba.width();
                        let h = rgba.height();
                        (
                            RendererResponse::CheckAck {
                                ok: true,
                                width: w,
                                height: h,
                                render_ms: renderer.measured_render_ms(),
                                animation_plan: renderer.animation_plan(),
                                diagnostics: renderer.diagnostics().to_vec(),
                                error: None,
                                error_line: None,
                            },
                            rgba.into_raw(),
                            false,
                        )
                    }
                    Err(e) => {
                        let mut diags = renderer.diagnostics().to_vec();
                        diags.push(e.to_diagnostic(Some("widget.html")));
                        (
                            RendererResponse::CheckAck {
                                ok: false,
                                width: 0,
                                height: 0,
                                render_ms: renderer.measured_render_ms(),
                                animation_plan: plan,
                                diagnostics: diags,
                                error: Some(e.to_string()),
                                error_line: e.line(),
                            },
                            Vec::new(),
                            false,
                        )
                    }
                }
            }
            Err(e) => (
                RendererResponse::CheckAck {
                    ok: false,
                    width: 0,
                    height: 0,
                    render_ms: None,
                    animation_plan: AnimationPlan::Static,
                    diagnostics: vec![e.to_diagnostic(Some("widget.html"))],
                    error: Some(e.to_string()),
                    error_line: e.line(),
                },
                Vec::new(),
                false,
            ),
        },
        RendererRequest::UnloadWidget { handle } => {
            state.widgets.remove(&handle);
            state.order.retain(|&h| h != handle);
            (RendererResponse::Ok, Vec::new(), false)
        }
        RendererRequest::Shutdown => (RendererResponse::Ok, Vec::new(), true),
    }
}

fn main() {
    if std::env::args().any(|a| a == "--version") {
        println!("{}", env!("CARGO_PKG_VERSION"));
        return;
    }

    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = BufWriter::new(stdout.lock());
    let mut state = State::new();

    while let Ok(Some((req, _))) = read_frame::<_, RendererRequest>(&mut reader) {
        let (resp, bin, quit) = handle_request(&mut state, req);
        if write_frame(&mut writer, &resp, &bin).is_err() {
            break;
        }
        if quit {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zerorgb_html::{load_example_widget, NowCtx, TemplateContext};

    #[test]
    fn handle_hello_load_render_check_shutdown() {
        let mut state = State::new();
        let (resp, _, quit) = handle_request(
            &mut state,
            RendererRequest::Hello {
                protocol_version: PROTOCOL_VERSION,
            },
        );
        assert!(!quit);
        assert!(matches!(resp, RendererResponse::HelloAck { .. }));

        let pkg = load_example_widget("ring").unwrap();
        let (resp, _, _) = handle_request(
            &mut state,
            RendererRequest::LoadWidget {
                widget: Box::new(pkg.clone()),
                width: 200,
                height: 200,
                round: false,
                fps: 15,
            },
        );
        let handle = match resp {
            RendererResponse::LoadWidgetAck {
                handle, used_vars, ..
            } => {
                assert!(used_vars.uses_cpu || used_vars.uses_all_sensors);
                handle
            }
            other => panic!("unexpected: {other:?}"),
        };

        let ctx = TemplateContext::build(
            ScreenCtx {
                width: 200,
                height: 200,
                round: false,
            },
            NowCtx::from_local(),
            &[],
            pkg.manifest.default_params_map(),
        );
        let (resp, bin, _) = handle_request(
            &mut state,
            RendererRequest::Render {
                handle,
                ctx: Box::new(ctx.clone()),
                t_ms: 0,
                width: 200,
                height: 200,
            },
        );
        match resp {
            RendererResponse::RenderAck { width, height, .. } => {
                assert_eq!((width, height), (200, 200));
                assert_eq!(bin.len(), 200 * 200 * 4);
            }
            other => panic!("unexpected: {other:?}"),
        }

        let (resp, bin, _) = handle_request(
            &mut state,
            RendererRequest::Check {
                widget: Box::new(pkg),
                ctx: Box::new(ctx.clone()),
                t_ms: 0,
                fps: 10,
            },
        );
        match resp {
            RendererResponse::CheckAck {
                ok, width, height, ..
            } => {
                assert!(ok);
                assert_eq!((width, height), (200, 200));
                assert_eq!(bin.len(), 200 * 200 * 4);
            }
            other => panic!("unexpected: {other:?}"),
        }

        let (resp, _, _) = handle_request(
            &mut state,
            RendererRequest::Render {
                handle: 9999,
                ctx: Box::new(ctx),
                t_ms: 0,
                width: 200,
                height: 200,
            },
        );
        assert!(matches!(
            resp,
            RendererResponse::Error { code, .. } if code == "unknown_handle"
        ));

        let (_, _, quit) = handle_request(&mut state, RendererRequest::Shutdown);
        assert!(quit);
    }
}
