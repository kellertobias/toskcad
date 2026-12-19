pub mod application;
pub mod architecture_navigation;
pub mod architecture_view;
pub mod artwork_import;
pub mod assembly;
mod auxiliary_preview;
pub mod camera;
mod camera_gestures;
pub mod controls;
pub mod drawings;
pub mod examples;
pub mod external_references;
pub mod file_picker;
pub mod icons;
pub mod initial_fit;
pub mod inspection;
mod inspector_actions;
pub mod library;
pub mod materials;
pub mod mechanical_import;
pub mod metadata_sidebar;
pub mod model_tree;
pub mod modeling;
pub mod navigation;
mod numeric_field;
pub mod parameter_editor;
mod point_entry;
pub mod preferences;
pub mod preview_capture;
mod quit_shortcut;

/// Called once at startup for command-line actions of the Windows GUI binary.
/// A console is never allocated. A launcher that supplied redirected handles
/// (including the MCP transport) already chose our streams.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn attach_parent_terminal() {
    use windows_sys::Win32::{
        Foundation::INVALID_HANDLE_VALUE,
        System::Console::{
            ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE,
            STD_OUTPUT_HANDLE,
        },
    };
    // SAFETY: We query only predefined handle slots. The borrowed handles are
    // neither dereferenced nor closed. The only possible attachment target is
    // this process's parent. A launcher without a console needs no fallback.
    unsafe {
        if [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
            .into_iter()
            .all(|slot| {
                let handle = GetStdHandle(slot);
                handle.is_null() || handle == INVALID_HANDLE_VALUE
            })
        {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}
pub mod recent_projects;
pub mod reference_repair;
pub mod reference_repair_set;
pub mod registry;
pub mod render_view;
mod response_trace;
pub mod ribbon_ui;
pub mod schedules;
mod selection_input;
mod sketch_snap;
pub mod storage;
mod surface_height_map;
pub mod svg_icon;
pub mod symbols;
pub mod transfer;
pub mod wood_navigation;
// Native host and reusable interaction controls. Domain and kernel ownership
// remain outside the UI.
pub use eframe::{
    App as NativeApplication, AppCreator, CreationContext, Frame as NativeFrame, egui,
};
pub fn launch_with_storage(storage: Box<dyn application::DocumentStorage>) -> Result<(), String> {
    launch_with(Box::new(move |_| {
        application::Application::new(storage)
            .map(|mut app| {
                app.set_system_language(localization::Language::system());
                Box::new(app) as Box<dyn eframe::App>
            })
            .map_err(|e| e.into())
    }))
}
fn native_viewport() -> egui::ViewportBuilder {
    let viewport = egui::ViewportBuilder::default()
        .with_inner_size([1360.0, 860.0])
        .with_min_inner_size(window_resize::MIN_CLIENT_SIZE)
        .with_decorations(true);
    #[cfg(target_os = "macos")]
    let viewport = viewport
        .with_fullsize_content_view(true)
        .with_title_shown(false)
        .with_titlebar_shown(false)
        .with_titlebar_buttons_shown(true);
    viewport
}

#[cfg(test)]
mod native_viewport_tests {
    #[test]
    fn native_window_frame_keeps_platform_caption_controls_available() {
        let viewport = super::native_viewport();
        assert_eq!(viewport.decorations, Some(true));

        #[cfg(target_os = "macos")]
        {
            assert_eq!(viewport.fullsize_content_view, Some(true));
            assert_eq!(viewport.titlebar_buttons_shown, Some(true));
        }
    }
}

/// The executable's composition root supplies the application implementation.
/// Document/command modules never need to initialize a window or a GPU device.
pub fn launch_with(application: AppCreator<'static>) -> Result<(), String> {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!(
        "../../../assets/branding/app/AppIcon.png"
    ))
    .map_err(|error| format!("Could not decode application icon: {error}"))?;
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions {
        depth_buffer: 32,
        viewport: native_viewport().with_icon(icon),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    #[cfg(target_os = "windows")]
    quit_shortcut::windows::configure(&mut options);
    // Finder "open document" requests can arrive before the first frame.
    #[cfg(target_os = "macos")]
    native_window::observe_open_documents();
    eframe::run_native(
        "ToskCAD",
        options,
        Box::new(move |cc| {
            theme::configure(&cc.egui_ctx);
            if let Some(render_state) = &cc.wgpu_render_state {
                viewport::install(render_state, &cc.egui_ctx);
            }
            application(cc)
        }),
    )
    .map_err(|e| e.to_string())
}

mod sketch_constraints;
pub mod sketch_context;
pub mod sketch_editor;
pub mod sketch_evaluation;
pub mod sketch_operations;
pub mod sketch_plane;
pub mod sketch_region_fill;
pub mod sketch_selection;
pub mod sketch_tools;

pub mod theme;
pub mod tool_artwork;
pub mod tool_search;

#[cfg(target_os = "macos")]
mod native_window;

pub mod shortcuts;
pub mod viewport;
mod window_resize;

pub mod exchange;
pub mod localization;
pub mod print;
pub mod sheet_pattern;
