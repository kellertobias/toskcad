use super::*;
use oxc::{
    allocator::Allocator,
    codegen::{Codegen, CodegenOptions},
    parser::Parser,
    semantic::SemanticBuilder,
    span::SourceType,
    transformer::{TransformOptions, Transformer},
};
use rquickjs::{
    CaughtError, Context, Ctx, Exception, Object, Runtime, context::EvalOptions, function::Func,
};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Default, Debug, PartialEq)]
pub(crate) struct Plan {
    pub inputs: BTreeMap<String, f64>,
    pub size: Option<[f64; 2]>,
    pub thickness: Option<f64>,
    pub holes: Vec<([f64; 2], f64)>,
    pub messages: Vec<String>,
    calls: usize,
}

impl Plan {
    fn charge(&mut self, ctx: &Ctx<'_>) -> rquickjs::Result<()> {
        self.calls += 1;
        if self.calls > 64 {
            return Err(Exception::throw_message(
                ctx,
                "CAD operation budget exceeded",
            ));
        }
        Ok(())
    }
}
fn dimension(x: f64) -> bool {
    (0.001..=1e6).contains(&x)
}

fn install<'js>(
    ctx: &Ctx<'js>,
    plan: &Rc<RefCell<Plan>>,
    inputs: BTreeMap<String, f64>,
) -> rquickjs::Result<()> {
    let cad = Object::new(ctx.clone())?;
    let state = plan.clone();
    cad.set(
        "input",
        Func::from(move |ctx: Ctx<'_>, name: String, default: f64| {
            let mut p = state.borrow_mut();
            p.charge(&ctx)?;
            let value = inputs.get(&name).copied().unwrap_or(default);
            if name.trim().is_empty()
                || name.len() > 64
                || name.chars().any(char::is_control)
                || !value.is_finite()
                || p.inputs.len() >= 32
            {
                return Err(Exception::throw_message(
                    &ctx,
                    "Use a short input name and a finite number (32 inputs maximum)",
                ));
            }
            p.inputs.insert(name, value);
            Ok(value)
        }),
    )?;
    let state = plan.clone();
    cad.set(
        "rectangle",
        Func::from(move |ctx: Ctx<'_>, w: f64, h: f64| {
            let mut p = state.borrow_mut();
            p.charge(&ctx)?;
            if p.size.is_some() || !dimension(w) || !dimension(h) {
                return Err(Exception::throw_message(
                    &ctx,
                    "Sketch one rectangle with positive dimensions",
                ));
            }
            p.size = Some([w, h]);
            Ok(())
        }),
    )?;
    let state = plan.clone();
    cad.set(
        "extrude",
        Func::from(move |ctx: Ctx<'_>, height: f64| {
            let mut p = state.borrow_mut();
            p.charge(&ctx)?;
            if p.size.is_none() || p.thickness.is_some() || !dimension(height) {
                return Err(Exception::throw_message(
                    &ctx,
                    "Extrude the rectangle once with a positive thickness",
                ));
            }
            p.thickness = Some(height);
            Ok(())
        }),
    )?;
    let state = plan.clone();
    cad.set(
        "holePattern",
        Func::from(
            move |ctx: Ctx<'_>, diameter: f64, nx: f64, ny: f64, x: f64, y: f64| {
                let mut p = state.borrow_mut();
                p.charge(&ctx)?;
                let fail = || {
                    Exception::throw_message(
                        &ctx,
                        "Use one grid of 1–64 non-overlapping holes inside the plate",
                    )
                };
                let [w, h] = p.size.ok_or_else(fail)?;
                if p.thickness.is_none()
                    || !p.holes.is_empty()
                    || !dimension(diameter)
                    || [nx, ny]
                        .iter()
                        .any(|n| !(1. ..=64.).contains(n) || n.fract() != 0.)
                    || nx * ny > 64.
                {
                    return Err(fail());
                }
                let pitch = |size: f64, inset: f64, n: f64| {
                    if !inset.is_finite() || inset <= diameter / 2. || inset >= size - diameter / 2.
                    {
                        return Err(fail());
                    }
                    if n == 1. {
                        return Ok(0.);
                    }
                    let step = (size - 2. * inset) / (n - 1.);
                    if step <= diameter {
                        return Err(fail());
                    }
                    Ok(step)
                };
                let (dx, dy) = (pitch(w, x, nx)?, pitch(h, y, ny)?);
                for j in 0..ny as usize {
                    for i in 0..nx as usize {
                        p.holes
                            .push(([x + i as f64 * dx, y + j as f64 * dy], diameter / 2.));
                    }
                }
                Ok(())
            },
        ),
    )?;
    let state = plan.clone();
    cad.set(
        "log",
        Func::from(
            move |ctx: Ctx<'_>, message: String| -> rquickjs::Result<()> {
                let mut p = state.borrow_mut();
                p.charge(&ctx)?;
                p.messages.push(message.chars().take(256).collect());
                Ok(())
            },
        ),
    )?;
    ctx.globals().set("cad", cad)
}

pub(crate) fn run(script: &Script, cancel: Arc<AtomicBool>) -> Result<Plan, String> {
    let deadline = Instant::now() + Duration::from_secs(2);
    let check = || {
        if cancel.load(Ordering::Relaxed) {
            Err("Generator cancelled".to_string())
        } else if Instant::now() >= deadline {
            Err("Generator timed out".to_string())
        } else {
            Ok(())
        }
    };
    check()?;
    if script.source.len() > MAX_SOURCE || script.inputs.len() > 32 {
        return Err("Generator exceeds 32 KiB or 32 inputs".into());
    }
    // Bound recursive descent before invoking the TypeScript parser. Count
    // punctuation even in comments and strings to keep this guard independent
    // of the grammar (templates, escapes and regular expressions included).
    let complexity = script
        .source
        .bytes()
        .filter(u8::is_ascii_punctuation)
        .count()
        + script.source.split_whitespace().count();
    if complexity > 512 {
        return Err("Script is too complex. Simplify the expressions or use a loop".into());
    }
    let file = script.language.file();
    let path = std::path::Path::new(file);
    let allocator = Allocator::default();
    let kind = match script.language {
        Language::TypeScript => SourceType::ts(),
        Language::JavaScript => SourceType::mjs(),
    };
    let parsed = Parser::new(&allocator, &script.source, kind).parse();
    let diagnostic = |d: &oxc::diagnostics::OxcDiagnostic| {
        let offset = d.labels.first().map_or(0, |l| l.offset());
        let line = 1 + script
            .source
            .bytes()
            .take(offset as usize)
            .filter(|b| *b == b'\n')
            .count();
        format!("{file}:{line} {}", d.message)
    };
    if let Some(d) = parsed.diagnostics.first() {
        return Err(diagnostic(d));
    }
    let mut program = parsed.program;
    let semantic = SemanticBuilder::new()
        .with_check_syntax_error(true)
        .build(&program);
    if let Some(d) = semantic.diagnostics.first() {
        return Err(diagnostic(d));
    }
    let transformed = Transformer::new(&allocator, path, &TransformOptions::default())
        .build_with_scoping(semantic.semantic.into_scoping(), &mut program);
    if let Some(d) = transformed.diagnostics.first() {
        return Err(diagnostic(d));
    }
    let output = Codegen::new()
        .with_options(CodegenOptions {
            source_map_path: Some(path.into()),
            ..Default::default()
        })
        .build(&program);
    check()?;
    let js_error = |e: rquickjs::Error| e.to_string();
    let runtime = Runtime::new().map_err(js_error)?;
    runtime.set_memory_limit(16 * 1024 * 1024);
    runtime.set_max_stack_size(512 * 1024);
    // Only synchronous work may contribute to a transaction. Never publish
    // partial output from a rejected promise or deferred modeling operation.
    let rejected = Rc::new(std::cell::Cell::new(false));
    let tracker = rejected.clone();
    runtime.set_host_promise_rejection_tracker(Some(Box::new(move |_, _, _, handled| {
        if !handled {
            tracker.set(true);
        }
    })));
    let stop = cancel.clone();
    runtime.set_interrupt_handler(Some(Box::new(move || {
        stop.load(Ordering::Relaxed) || Instant::now() >= deadline
    })));
    // No module loader, process, file, timer or networking bindings.
    let context = Context::full(&runtime).map_err(js_error)?;
    let plan = Rc::new(RefCell::new(Plan::default()));
    let result = context.with(|ctx| {
        install(&ctx, &plan, script.inputs.clone()).map_err(js_error)?;
        let mut options = EvalOptions::default();
        options.filename = Some(file.into());
        CaughtError::catch(&ctx, ctx.eval_with_options::<(), _>(output.code, options)).map_err(
            |e| {
                let CaughtError::Exception(ex) = e else {
                    return format!("{file} {e}");
                };
                let stack = ex.stack().unwrap_or_default();
                let position = stack
                    .lines()
                    .find_map(|s| s.split_once(file).map(|(_, pos)| pos))
                    .unwrap_or("");
                let mut numbers = position
                    .split(|c: char| !c.is_ascii_digit())
                    .filter_map(|s| s.parse::<u32>().ok());
                let line = numbers.next().unwrap_or(1).saturating_sub(1);
                let col = numbers.next().unwrap_or(1).saturating_sub(1);
                let original = output
                    .map
                    .as_ref()
                    .and_then(|m| m.lookup_token(&m.generate_lookup_table(), line, col))
                    .map_or(line, |t| t.get_src_line());
                format!(
                    "{file}:{} {}",
                    original + 1,
                    ex.message()
                        .unwrap_or_default()
                        .chars()
                        .take(512)
                        .collect::<String>()
                )
            },
        )
    });
    check()?;
    result?;
    if rejected.get() || runtime.is_job_pending() {
        return Err(format!(
            "{file} Use synchronous operations. Promises and imports are unsupported"
        ));
    }
    let result = plan.take();
    if result.calls > 64 {
        return Err("CAD operation budget exceeded".into());
    }
    if result.thickness.is_none() {
        return Err("Draw a rectangle and extrude it before applying".into());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn evaluate(source: &str) -> Result<Plan, String> {
        run(
            &Script {
                source: source.into(),
                ..Script::default()
            },
            Arc::default(),
        )
    }
    #[test]
    fn same_plate_in_both_languages() {
        let ts = evaluate(EXAMPLE).unwrap();
        let js = run(
            &Script {
                language: Language::JavaScript,
                source: EXAMPLE.replace(": number", ""),
                ..Script::default()
            },
            Arc::default(),
        )
        .unwrap();
        assert_eq!(ts, js);
        assert_eq!(ts.size, Some([120., 80.]));
        assert_eq!(ts.holes.len(), 4);
        assert_eq!(ts.holes[3], ([110., 70.], 2.5));
        assert_eq!(ts.messages, ["Four mounting holes"]);
    }

    #[test]
    fn original_source_line_survives_type_erasure() {
        for (src, line, message) in [
            (
                "type Size = number;\n\nconst size: Size=10;\nthrow new Error('test');",
                4,
                "test",
            ),
            ("type Size = number;\n\ncad.rectangle(-1,5);", 3, "positive"),
            ("type Size = number;\nconst x = ;", 2, ""),
        ] {
            let error = evaluate(src).unwrap_err();
            assert!(
                error.contains(&format!("generator.ts:{line}")) && error.contains(message),
                "{error}"
            );
        }
    }

    #[test]
    fn no_external_host_capabilities_or_shared_globals() {
        evaluate(&format!("globalThis.marker = 1;\n{EXAMPLE}")).unwrap();
        evaluate(&format!(r#"
            for (const key of ["marker","fetch","XMLHttpRequest","WebSocket","process","require","Deno","std","os","readFile"]) {{
                if (typeof globalThis[key] !== "undefined" || key in cad) throw new Error(key);
            }}
            {EXAMPLE}
        "#)).unwrap();
        for src in [
            "require('fs')",
            "fetch('https://example.invalid')",
            "cad.readFile('test')",
        ] {
            assert!(evaluate(&format!("{EXAMPLE}\n{src}")).is_err());
        }
    }

    #[test]
    fn rejects_invalid_grid_and_operation_overrun_even_if_caught() {
        for args in [
            "2, 1.5, 2, 4, 4",
            "1, 10, 10, 4, 4",
            "6, 3, 3, 4, 4",
            "2, 1, 1, NaN, 4",
            "2, 1, 1, 1, 4",
        ] {
            assert!(
                evaluate(&format!(
                    "cad.rectangle(12,12);cad.extrude(2);cad.holePattern({args});"
                ))
                .is_err()
            );
        }
        let err = evaluate(&format!(
            "{EXAMPLE}\ntry {{for(let i=0;i<80;i++) cad.log('x')}}catch(e){{}}"
        ))
        .unwrap_err();
        assert!(err.contains("budget"), "{err}");
        assert!(evaluate(&"(".repeat(20000)).is_err());
        assert!(evaluate(&format!("{EXAMPLE}\nnew ArrayBuffer(64 * 1024 * 1024)")).is_err());
    }

    #[test]
    fn rejects_deferred_geometry_and_async_failures() {
        for suffix in [
            "Promise.resolve().then(() => cad.log('late'))",
            "Promise.reject('failure')",
            "import('fs')",
        ] {
            let error = evaluate(&format!("{EXAMPLE}\n{suffix}")).unwrap_err();
            assert!(error.contains("synchronous"), "{error}");
        }
    }

    #[test]
    fn interrupts_while_running() {
        let flag = Arc::new(AtomicBool::new(false));
        let cancel = flag.clone();
        let worker = std::thread::spawn(move || {
            run(
                &Script {
                    source: "for(;;){}".into(),
                    ..Script::default()
                },
                cancel,
            )
        });
        std::thread::sleep(Duration::from_millis(50));
        flag.store(true, Ordering::Relaxed);
        assert!(worker.join().unwrap().unwrap_err().contains("cancelled"));
    }
}
