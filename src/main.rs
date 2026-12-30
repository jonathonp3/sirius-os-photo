mod image_ops;
mod state;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::gio;
use gtk4::glib::prelude::*;
use gtk4::prelude::*;
use image::DynamicImage;
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::image_ops::{
    CropRect, ExportOptions, FillMode, Filter, ImageInfo, LoadedImage, OutputFormat,
};
use crate::state::{AppSettings, State};

const IMAGE_MIME_TYPES: &[&str] = &[
    "image/jpeg",
    "image/png",
    "image/webp",
    "image/tiff",
    "image/bmp",
    "image/gif",
    "image/heic",
    "image/heif",
    "image/avif",
    "image/heic-sequence",
    "image/heif-sequence",
    "image/avif-sequence",
];

thread_local! {
    static CURRENT_EDITOR: RefCell<Option<Rc<Editor>>> = const { RefCell::new(None) };
    static THEME_WATCHERS_INSTALLED: Cell<bool> = const { Cell::new(false) };
}

struct BundledTheme {
    name: &'static str,
    light: Option<&'static str>,
    dark: &'static str,
}

const BUNDLED_THEMES: &[BundledTheme] = &[
    BundledTheme {
        name: "Sweet",
        light: Some(include_str!("../themes/libadwaita/Sweet/light.css")),
        dark: include_str!("../themes/libadwaita/Sweet/dark.css"),
    },
    BundledTheme {
        name: "Sweet-Ambar",
        light: Some(include_str!("../themes/libadwaita/Sweet-Ambar/light.css")),
        dark: include_str!("../themes/libadwaita/Sweet-Ambar/dark.css"),
    },
    BundledTheme {
        name: "Sweet-Ambar-Blue",
        light: Some(include_str!("../themes/libadwaita/Sweet-Ambar-Blue/light.css")),
        dark: include_str!("../themes/libadwaita/Sweet-Ambar-Blue/dark.css"),
    },
    BundledTheme {
        name: "Sweet-Ambar-Blue-Dark",
        light: None,
        dark: include_str!("../themes/libadwaita/Sweet-Ambar-Blue-Dark/dark.css"),
    },
    BundledTheme {
        name: "Sweet-Dark",
        light: None,
        dark: include_str!("../themes/libadwaita/Sweet-Dark/dark.css"),
    },
    BundledTheme {
        name: "Sweet-mars",
        light: None,
        dark: include_str!("../themes/libadwaita/Sweet-mars/dark.css"),
    },
    BundledTheme {
        name: "Space-dark",
        light: Some(include_str!("../themes/libadwaita/Space-dark/light.css")),
        dark: include_str!("../themes/libadwaita/Space-dark/dark.css"),
    },
];

fn theme_overlay_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![
        gtk::glib::user_data_dir().join("themes"),
        gtk::glib::home_dir().join(".themes"),
    ];
    dirs.extend(
        gtk::glib::system_data_dirs()
            .into_iter()
            .map(|directory| directory.join("themes")),
    );
    dirs
}

fn safe_theme_name(theme_name: &str) -> bool {
    !theme_name.is_empty()
        && theme_name != "."
        && theme_name != ".."
        && !theme_name.contains('/')
}

fn find_theme_directory_overlay_in(
    theme_dirs: &[PathBuf],
    theme_name: &str,
    dark: bool,
) -> Option<PathBuf> {
    if !safe_theme_name(theme_name) {
        return None;
    }
    let preferred = if dark { "dark.css" } else { "light.css" };
    let fallback = if dark { "light.css" } else { "dark.css" };
    for theme_root in theme_dirs {
        let overlay_dir = theme_root.join(theme_name).join("libadwaita");
        for filename in [preferred, fallback] {
            let path = overlay_dir.join(filename);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

fn bundled_theme(theme_name: &str, dark: bool) -> Option<&'static str> {
    let theme = BUNDLED_THEMES
        .iter()
        .find(|theme| theme.name == theme_name)?;
    if dark {
        Some(theme.dark)
    } else if let Some(light) = theme.light {
        Some(light)
    } else {
        Some(theme.dark)
    }
}

fn system_theme_overlay(theme_name: &str, dark: bool) -> Option<String> {
    if let Some(path) =
        find_theme_directory_overlay_in(&theme_overlay_dirs(), theme_name, dark)
    {
        if let Ok(css) = std::fs::read_to_string(path) {
            return Some(css);
        }
    }
    bundled_theme(theme_name, dark).map(str::to_string)
}

fn install_theme_watchers(editor: &Rc<Editor>) {
    if THEME_WATCHERS_INSTALLED.with(|installed| installed.replace(true)) {
        return;
    }
    let weak = Rc::downgrade(editor);
    editor
        .interface_settings
        .connect_changed(Some("gtk-theme"), move |_, _| {
            if let Some(editor) = weak.upgrade() {
                if editor.state.borrow().settings.theme == "system" {
                    editor.refresh_system_overlay();
                }
            }
        });
    let weak = Rc::downgrade(editor);
    adw::StyleManager::default().connect_dark_notify(move |_| {
        if let Some(editor) = weak.upgrade() {
            if editor.state.borrow().settings.theme == "system" {
                editor.refresh_system_overlay();
            }
        }
    });
}

fn main() -> gtk::glib::ExitCode {
    if std::env::args().any(|argument| argument == "--version") {
        println!("auriga {}", env!("CARGO_PKG_VERSION"));
        return gtk::glib::ExitCode::SUCCESS;
    }

    let application = adw::Application::builder()
        .application_id("org.siriusos.Auriga")
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();

    application.connect_activate(|application| {
        let editor = ensure_editor(application);
        editor.window.present();
    });
    application.connect_open(|application, files, _| {
        let editor = ensure_editor(application);
        let paths: Vec<PathBuf> = files.iter().filter_map(|file| file.path()).collect();
        let first_dir = paths
            .first()
            .and_then(|path| path.parent())
            .map(Path::to_path_buf);
        editor.remember_open_dir(first_dir.as_deref());
        editor.record_recent_files(&paths);
        editor.add_files(paths);
        editor.window.present();
    });

    application.run()
}

fn ensure_editor(application: &adw::Application) -> Rc<Editor> {
    if let Some(editor) = CURRENT_EDITOR.with(|slot| slot.borrow().clone()) {
        return editor;
    }
    let editor = Editor::new(application);
    CURRENT_EDITOR.with(|slot| *slot.borrow_mut() = Some(editor.clone()));
    editor.refresh_system_overlay();
    install_theme_watchers(&editor);
    editor
}

#[derive(Clone, Copy, Debug, Default)]
struct Transform {
    rotate_90: u8,
    flip_h: bool,
    flip_v: bool,
}

enum BatchEvent {
    Item {
        success: bool,
        error: Option<String>,
    },
    Done {
        cancelled: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ZoomMode {
    Fit,
    Percent(f64),
}

struct Editor {
    window: adw::ApplicationWindow,
    header_bar: adw::HeaderBar,
    left_panel: gtk::Box,
    right_panel: gtk::ScrolledWindow,
    left_separator: gtk::Separator,
    right_separator: gtk::Separator,
    list: gtk::ListBox,
    picture: gtk::Picture,
    preview_stack: gtk::Stack,
    zoom: RefCell<ZoomMode>,
    zoom_label: gtk::Label,
    settings_window: RefCell<Option<adw::Window>>,
    custom_css_provider: RefCell<Option<gtk::CssProvider>>,
    system_overlay_provider: RefCell<Option<gtk::CssProvider>>,
    interface_settings: gio::Settings,
    crop_switch: gtk::Switch,
    crop_x_spin: gtk::SpinButton,
    crop_y_spin: gtk::SpinButton,
    crop_width_spin: gtk::SpinButton,
    crop_height_spin: gtk::SpinButton,
    crop_drag_start: Cell<(f64, f64)>,
    metadata_label: gtk::Label,
    width_spin: gtk::SpinButton,
    height_spin: gtk::SpinButton,
    resize_switch: gtk::Switch,
    keep_aspect_switch: gtk::Switch,
    force_exact_switch: gtk::Switch,
    fill_mode_dropdown: gtk::DropDown,
    filter_dropdown: gtk::DropDown,
    format_dropdown: gtk::DropDown,
    quality_spin: gtk::SpinButton,
    preserve_metadata_switch: gtk::Switch,
    remove_gps_switch: gtk::Switch,
    output_label: gtk::Label,
    export_button: gtk::Button,
    header_export_button: gtk::Button,
    recent_box: gtk::Box,
    recent_popover: gtk::Popover,
    export_progress: gtk::ProgressBar,
    cancel_button: gtk::Button,
    status: gtk::Label,
    panels_hidden: Cell<bool>,
    files: RefCell<Vec<PathBuf>>,
    output_dir: RefCell<Option<PathBuf>>,
    state: RefCell<State>,
    cancel_flag: RefCell<Option<Arc<AtomicBool>>>,
    current: RefCell<Option<Rc<DynamicImage>>>,
    transform: RefCell<Transform>,
    updating_dimensions: Cell<bool>,
    updating_crop: Cell<bool>,
}

impl Editor {
    fn new(application: &adw::Application) -> Rc<Self> {
        let state = State::load();
        let defaults = state.settings.clone();
        let initial_output = state.last_export_dir.clone();
        apply_theme(&defaults.theme);
        let window = adw::ApplicationWindow::builder()
            .application(application)
            .title("Auriga")
            .default_width(defaults.window_width.unwrap_or(1280).max(640) as i32)
            .default_height(defaults.window_height.unwrap_or(820).max(480) as i32)
            .build();
        let custom_css_provider = load_custom_theme(defaults.custom_theme_file.as_deref());

        let header = adw::HeaderBar::new();
        let title = adw::WindowTitle::new("Auriga", "");
        header.set_title_widget(Some(&title));

        let open_button = gtk::Button::from_icon_name("folder-open-symbolic");
        open_button.set_tooltip_text(Some("Open images"));
        open_button.set_action_name(Some("win.open"));
        let export_button = gtk::Button::with_label("Export all");
        export_button.add_css_class("suggested-action");
        export_button.set_sensitive(false);
        let hide_panels_button = gtk::Button::from_icon_name("view-conceal-symbolic");
        hide_panels_button.set_tooltip_text(Some("Hide all panels (F10 or H)"));
        let fullscreen_button = gtk::Button::from_icon_name("view-fullscreen-symbolic");
        fullscreen_button.set_tooltip_text(Some(
            "Toggle fullscreen (F11). Press F10 or H to hide or show panels.",
        ));
        let previous_button = gtk::Button::from_icon_name("go-previous-symbolic");
        previous_button.set_tooltip_text(Some("Previous image (Left)"));
        let next_button = gtk::Button::from_icon_name("go-next-symbolic");
        next_button.set_tooltip_text(Some("Next image (Right)"));
        let recent_popover = gtk::Popover::new();
        let recent_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
        recent_box.set_margin_top(8);
        recent_box.set_margin_bottom(8);
        recent_box.set_margin_start(8);
        recent_box.set_margin_end(8);
        recent_popover.set_child(Some(&recent_box));
        let recent_button = gtk::MenuButton::new();
        recent_button.set_icon_name("document-open-recent-symbolic");
        recent_button.set_tooltip_text(Some("Recent files and folders"));
        recent_button.set_popover(Some(&recent_popover));
        let menu = gio::Menu::new();
        let file_section = gio::Menu::new();
        file_section.append(Some("Open…"), Some("win.open"));
        file_section.append(Some("Open Folder…"), Some("win.open-folder"));
        file_section.append(Some("Print…"), Some("win.print"));
        let app_section = gio::Menu::new();
        app_section.append(Some("Settings"), Some("win.settings"));
        app_section.append(Some("Keyboard Shortcuts"), Some("win.shortcuts"));
        app_section.append(Some("About Auriga"), Some("win.about"));
        menu.append_section(None, &file_section);
        menu.append_section(None, &app_section);
        let menu_button = gtk::MenuButton::new();
        menu_button.set_icon_name("open-menu-symbolic");
        menu_button.set_primary(true);
        menu_button.set_tooltip_text(Some("Main menu"));
        menu_button.set_menu_model(Some(&menu));
        header.pack_start(&open_button);
        header.pack_start(&previous_button);
        header.pack_start(&next_button);
        header.pack_start(&recent_button);
        header.pack_end(&export_button);
        header.pack_end(&hide_panels_button);
        header.pack_end(&fullscreen_button);
        header.pack_end(&menu_button);

        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::Single);
        list.set_activate_on_single_click(true);
        let list_scroll = gtk::ScrolledWindow::builder()
            .child(&list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .build();
        list_scroll.set_size_request(220, -1);
        let images_heading = section_heading("Images");
        let left = gtk::Box::new(gtk::Orientation::Vertical, 6);
        left.set_margin_top(10);
        left.set_margin_bottom(10);
        left.set_margin_start(10);
        left.set_margin_end(10);
        left.append(&images_heading);
        left.append(&list_scroll);

        let picture = gtk::Picture::new();
        picture.set_content_fit(gtk::ContentFit::Contain);
        picture.set_can_shrink(true);
        picture.set_halign(gtk::Align::Center);
        picture.set_valign(gtk::Align::Center);
        picture.set_hexpand(true);
        picture.set_vexpand(true);
        let preview = gtk::ScrolledWindow::new();
        preview.set_child(Some(&picture));
        preview.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
        preview.set_hexpand(true);
        preview.set_vexpand(true);
        let empty_page = adw::StatusPage::new();
        empty_page.set_icon_name(Some("folder-pictures-symbolic"));
        empty_page.set_title("Open Photos");
        empty_page.set_description(Some("Drag and drop images here"));
        let empty_actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        empty_actions.set_halign(gtk::Align::Center);
        let empty_open_button = gtk::Button::with_label("Open Files…");
        empty_open_button.add_css_class("pill");
        empty_open_button.add_css_class("suggested-action");
        empty_open_button.set_action_name(Some("win.open"));
        let empty_folder_button = gtk::Button::with_label("Open Folder…");
        empty_folder_button.add_css_class("pill");
        empty_folder_button.set_action_name(Some("win.open-folder"));
        empty_actions.append(&empty_open_button);
        empty_actions.append(&empty_folder_button);
        empty_page.set_child(Some(&empty_actions));
        let preview_stack = gtk::Stack::new();
        preview_stack.set_hexpand(true);
        preview_stack.set_vexpand(true);
        preview_stack.add_named(&preview, Some("image"));
        preview_stack.add_named(&empty_page, Some("empty"));
        preview_stack.set_visible_child_name("empty");

        let metadata_label = gtk::Label::new(Some("No image selected"));
        metadata_label.set_wrap(true);
        metadata_label.set_xalign(0.0);
        metadata_label.set_selectable(true);
        metadata_label.add_css_class("dim-label");

        let width_spin = dimension_spin();
        let height_spin = dimension_spin();
        width_spin.set_sensitive(false);
        height_spin.set_sensitive(false);
        let resize_switch = gtk::Switch::new();
        let keep_aspect_switch = gtk::Switch::new();
        keep_aspect_switch.set_active(true);
        keep_aspect_switch.set_sensitive(false);
        let force_exact_switch = gtk::Switch::new();
        force_exact_switch.set_active(true);
        force_exact_switch.set_sensitive(false);
        let fill_mode_labels: Vec<&str> = FillMode::ALL.iter().map(|mode| mode.label()).collect();
        let fill_mode_dropdown = gtk::DropDown::from_strings(&fill_mode_labels);
        fill_mode_dropdown.set_sensitive(false);
        let filter_labels: Vec<&str> = Filter::ALL.iter().map(|filter| filter.label()).collect();
        let filter_dropdown = gtk::DropDown::from_strings(&filter_labels);
        filter_dropdown.set_selected(3);

        let resize_grid = gtk::Grid::new();
        resize_grid.set_row_spacing(8);
        resize_grid.set_column_spacing(10);
        resize_grid.attach(&gtk::Label::new(Some("Enable resize")), 0, 0, 1, 1);
        resize_grid.attach(&resize_switch, 1, 0, 1, 1);
        resize_grid.attach(&gtk::Label::new(Some("Width")), 0, 1, 1, 1);
        resize_grid.attach(&width_spin, 1, 1, 1, 1);
        resize_grid.attach(&gtk::Label::new(Some("Height")), 0, 2, 1, 1);
        resize_grid.attach(&height_spin, 1, 2, 1, 1);
        resize_grid.attach(&gtk::Label::new(Some("Keep aspect ratio")), 0, 3, 1, 1);
        resize_grid.attach(&keep_aspect_switch, 1, 3, 1, 1);
        resize_grid.attach(&gtk::Label::new(Some("Force exact size")), 0, 4, 1, 1);
        resize_grid.attach(&force_exact_switch, 1, 4, 1, 1);
        resize_grid.attach(&gtk::Label::new(Some("Exact-size mode")), 0, 5, 1, 1);
        resize_grid.attach(&fill_mode_dropdown, 1, 5, 1, 1);
        resize_grid.attach(&gtk::Label::new(Some("Resampling")), 0, 6, 1, 1);
        resize_grid.attach(&filter_dropdown, 1, 6, 1, 1);
        let album_art_button = gtk::Button::with_label("Album art 500×500");
        album_art_button.set_tooltip_text(Some(
            "Fit the image inside 500×500 and center it on a white canvas; export JPEG",
        ));

        let rotate_left = gtk::Button::with_label("Rotate left");
        let rotate_right = gtk::Button::with_label("Rotate right");
        let rotate_180 = gtk::Button::with_label("Rotate 180°");
        let flip_h = gtk::Button::with_label("Flip H");
        let flip_v = gtk::Button::with_label("Flip V");
        let reset = gtk::Button::with_label("Reset");
        let transform_grid = gtk::Grid::new();
        transform_grid.set_row_spacing(8);
        transform_grid.set_column_spacing(8);
        transform_grid.attach(&rotate_left, 0, 0, 1, 1);
        transform_grid.attach(&rotate_right, 1, 0, 1, 1);
        transform_grid.attach(&rotate_180, 0, 1, 1, 1);
        transform_grid.attach(&reset, 1, 1, 1, 1);
        transform_grid.attach(&flip_h, 0, 2, 1, 1);
        transform_grid.attach(&flip_v, 1, 2, 1, 1);
        let zoom_out_button = gtk::Button::from_icon_name("zoom-out-symbolic");
        zoom_out_button.set_tooltip_text(Some("Zoom out (Ctrl+scroll down)"));
        zoom_out_button.add_css_class("flat");
        let zoom_fit_button = gtk::Button::from_icon_name("zoom-fit-best-symbolic");
        zoom_fit_button.set_tooltip_text(Some("Fit the image in the window"));
        zoom_fit_button.add_css_class("flat");
        let zoom_actual_button = gtk::Button::from_icon_name("zoom-original-symbolic");
        zoom_actual_button.set_tooltip_text(Some("Show at 100% zoom"));
        zoom_actual_button.add_css_class("flat");
        let zoom_in_button = gtk::Button::from_icon_name("zoom-in-symbolic");
        zoom_in_button.set_tooltip_text(Some("Zoom in (Ctrl+scroll up)"));
        zoom_in_button.add_css_class("flat");
        let zoom_label = gtk::Label::new(Some("Zoom: Fit"));
        zoom_label.set_xalign(0.0);
        let zoom_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        zoom_row.append(&zoom_out_button);
        zoom_row.append(&zoom_fit_button);
        zoom_row.append(&zoom_actual_button);
        zoom_row.append(&zoom_in_button);
        zoom_label.set_hexpand(true);
        zoom_label.set_halign(gtk::Align::End);
        zoom_row.append(&zoom_label);

        let crop_switch = gtk::Switch::new();
        let crop_x_spin = coordinate_spin();
        let crop_y_spin = coordinate_spin();
        let crop_width_spin = dimension_spin();
        let crop_height_spin = dimension_spin();
        crop_x_spin.set_sensitive(false);
        crop_y_spin.set_sensitive(false);
        crop_width_spin.set_sensitive(false);
        crop_height_spin.set_sensitive(false);
        let crop_grid = gtk::Grid::new();
        crop_grid.set_row_spacing(8);
        crop_grid.set_column_spacing(10);
        crop_grid.attach(&gtk::Label::new(Some("Enable crop")), 0, 0, 1, 1);
        crop_grid.attach(&crop_switch, 1, 0, 1, 1);
        crop_grid.attach(&gtk::Label::new(Some("X")), 0, 1, 1, 1);
        crop_grid.attach(&crop_x_spin, 1, 1, 1, 1);
        crop_grid.attach(&gtk::Label::new(Some("Y")), 0, 2, 1, 1);
        crop_grid.attach(&crop_y_spin, 1, 2, 1, 1);
        crop_grid.attach(&gtk::Label::new(Some("Width")), 0, 3, 1, 1);
        crop_grid.attach(&crop_width_spin, 1, 3, 1, 1);
        crop_grid.attach(&gtk::Label::new(Some("Height")), 0, 4, 1, 1);
        crop_grid.attach(&crop_height_spin, 1, 4, 1, 1);
        let crop_hint = gtk::Label::new(Some(
            "Enable crop, then drag on the photo to select a region.",
        ));
        crop_hint.set_wrap(true);
        crop_hint.set_xalign(0.0);
        crop_hint.add_css_class("dim-label");
        let reset_crop_button = gtk::Button::with_label("Reset crop");

        let format_labels: Vec<&str> = OutputFormat::ALL
            .iter()
            .map(|format| format.label())
            .collect();
        let format_dropdown = gtk::DropDown::from_strings(&format_labels);
        format_dropdown.set_selected(defaults.default_format);
        let quality_spin = gtk::SpinButton::with_range(1.0, 100.0, 1.0);
        quality_spin.set_digits(0);
        quality_spin.set_numeric(true);
        quality_spin.set_value(f64::from(defaults.default_quality));
        quality_spin.set_sensitive(defaults.default_format == OutputFormat::Jpeg as u32);
        let preserve_metadata_switch = gtk::Switch::new();
        preserve_metadata_switch.set_active(defaults.preserve_metadata);
        let remove_gps_switch = gtk::Switch::new();
        remove_gps_switch.set_active(defaults.remove_gps);
        remove_gps_switch.set_sensitive(defaults.preserve_metadata);
        filter_dropdown.set_selected(defaults.default_filter);
        fill_mode_dropdown.set_selected(defaults.default_fill_mode);
        let output_label = gtk::Label::new(Some(
            &initial_output
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "Not set".to_string()),
        ));
        output_label.set_xalign(0.0);
        output_label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        let choose_output_button = gtk::Button::with_label("Choose…");
        let output_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        output_row.append(&output_label);
        output_label.set_hexpand(true);
        output_row.append(&choose_output_button);

        let export_panel_button = gtk::Button::with_label("Export all");
        export_panel_button.add_css_class("suggested-action");
        export_panel_button.set_sensitive(false);

        let export_grid = gtk::Grid::new();
        export_grid.set_row_spacing(8);
        export_grid.set_column_spacing(10);
        export_grid.attach(&gtk::Label::new(Some("Format")), 0, 0, 1, 1);
        export_grid.attach(&format_dropdown, 1, 0, 1, 1);
        export_grid.attach(&gtk::Label::new(Some("JPEG quality")), 0, 1, 1, 1);
        export_grid.attach(&quality_spin, 1, 1, 1, 1);
        export_grid.attach(&gtk::Label::new(Some("Preserve EXIF metadata")), 0, 2, 1, 1);
        export_grid.attach(&preserve_metadata_switch, 1, 2, 1, 1);
        export_grid.attach(&gtk::Label::new(Some("Remove GPS location")), 0, 3, 1, 1);
        export_grid.attach(&remove_gps_switch, 1, 3, 1, 1);
        export_grid.attach(&gtk::Label::new(Some("Output folder")), 0, 4, 1, 1);
        export_grid.attach(&output_row, 1, 4, 1, 1);
        export_grid.attach(&export_panel_button, 0, 5, 2, 1);
        let export_progress = gtk::ProgressBar::new();
        export_progress.set_visible(false);
        export_progress.set_hexpand(true);
        let cancel_button = gtk::Button::with_label("Cancel");
        cancel_button.set_visible(false);
        let export_progress_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        export_progress_row.append(&export_progress);
        export_progress_row.append(&cancel_button);
        let supported_formats_button = gtk::Button::with_label("Supported formats");

        let controls = gtk::Box::new(gtk::Orientation::Vertical, 12);
        controls.set_margin_top(14);
        controls.set_margin_bottom(14);
        controls.set_margin_start(14);
        controls.set_margin_end(14);
        controls.append(&section_heading("Metadata"));
        controls.append(&metadata_label);
        controls.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        controls.append(&section_heading("Resize"));
        controls.append(&resize_grid);
        controls.append(&album_art_button);
        controls.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        controls.append(&section_heading("Transform"));
        controls.append(&transform_grid);
        controls.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        controls.append(&section_heading("Crop"));
        controls.append(&crop_grid);
        controls.append(&crop_hint);
        controls.append(&reset_crop_button);
        controls.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        controls.append(&section_heading("View"));
        controls.append(&zoom_row);
        controls.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        controls.append(&section_heading("Export"));
        controls.append(&export_grid);
        controls.append(&export_progress_row);
        controls.append(&supported_formats_button);

        let controls_scroll = gtk::ScrolledWindow::builder()
            .child(&controls)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .build();
        controls_scroll.set_size_request(380, -1);

        let panes = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        panes.set_hexpand(true);
        panes.set_vexpand(true);
        let left_separator = gtk::Separator::new(gtk::Orientation::Vertical);
        let right_separator = gtk::Separator::new(gtk::Orientation::Vertical);
        panes.append(&left);
        panes.append(&left_separator);
        panes.append(&preview_stack);
        panes.append(&right_separator);
        panes.append(&controls_scroll);

        let status = gtk::Label::new(Some("Open images to begin"));
        status.set_xalign(0.0);
        status.set_margin_top(4);
        status.set_margin_bottom(6);
        status.set_margin_start(12);
        status.set_margin_end(12);
        status.add_css_class("dim-label");
        status.set_ellipsize(gtk::pango::EllipsizeMode::Middle);

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.add_bottom_bar(&status);
        toolbar.set_content(Some(&panes));
        window.set_content(Some(&toolbar));

        let editor = Rc::new(Self {
            window: window.clone(),
            header_bar: header,
            left_panel: left,
            right_panel: controls_scroll,
            left_separator,
            right_separator,
            list,
            picture,
            preview_stack: preview_stack.clone(),
            zoom: RefCell::new(ZoomMode::Fit),
            zoom_label,
            settings_window: RefCell::new(None),
            custom_css_provider: RefCell::new(custom_css_provider),
            system_overlay_provider: RefCell::new(None),
            interface_settings: gio::Settings::new("org.gnome.desktop.interface"),
            crop_switch,
            crop_x_spin,
            crop_y_spin,
            crop_width_spin,
            crop_height_spin,
            crop_drag_start: Cell::new((0.0, 0.0)),
            metadata_label,
            width_spin,
            height_spin,
            resize_switch,
            keep_aspect_switch,
            force_exact_switch,
            fill_mode_dropdown,
            filter_dropdown,
            format_dropdown,
            quality_spin,
            preserve_metadata_switch,
            remove_gps_switch,
            output_label,
            export_button: export_panel_button.clone(),
            header_export_button: export_button.clone(),
            recent_box,
            recent_popover,
            export_progress,
            cancel_button,
            status,
            panels_hidden: Cell::new(false),
            files: RefCell::new(Vec::new()),
            output_dir: RefCell::new(initial_output),
            state: RefCell::new(state),
            cancel_flag: RefCell::new(None),
            current: RefCell::new(None),
            transform: RefCell::new(Transform::default()),
            updating_dimensions: Cell::new(false),
            updating_crop: Cell::new(false),
        });

        add_editor_action(&window, "open", &editor, |editor| {
            editor.open_files_dialog();
        });
        add_editor_action(&window, "open-folder", &editor, |editor| {
            editor.open_folder_dialog();
        });
        add_editor_action(&window, "print", &editor, |editor| {
            editor.print_current();
        });
        add_editor_action(&window, "settings", &editor, |editor| {
            editor.show_settings();
        });
        add_editor_action(&window, "shortcuts", &editor, |editor| {
            editor.show_shortcuts();
        });
        add_editor_action(&window, "about", &editor, |editor| {
            editor.show_about();
        });
        let weak = Rc::downgrade(&editor);
        export_panel_button.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.export_all();
            }
        });
        let weak = Rc::downgrade(&editor);
        let header_export_button = export_button.clone();
        header_export_button.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.export_all();
            }
        });
        let weak = Rc::downgrade(&editor);
        previous_button.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.select_relative(-1);
            }
        });
        let weak = Rc::downgrade(&editor);
        next_button.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.select_relative(1);
            }
        });
        let weak = Rc::downgrade(&editor);
        zoom_out_button.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.zoom_by(0.8);
            }
        });
        let weak = Rc::downgrade(&editor);
        zoom_fit_button.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.set_zoom_fit();
            }
        });
        let weak = Rc::downgrade(&editor);
        zoom_actual_button.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.set_zoom_actual();
            }
        });
        let weak = Rc::downgrade(&editor);
        zoom_in_button.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.zoom_by(1.25);
            }
        });
        let weak = Rc::downgrade(&editor);
        supported_formats_button.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.show_supported_formats();
            }
        });
        let weak = Rc::downgrade(&editor);
        hide_panels_button.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.show_panels(false);
            }
        });
        let weak = Rc::downgrade(&editor);
        fullscreen_button.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.toggle_fullscreen();
            }
        });
        let fullscreen_icon = fullscreen_button.clone();
        let weak = Rc::downgrade(&editor);
        editor.window.connect_fullscreened_notify(move |window| {
            fullscreen_icon.set_icon_name(if window.is_fullscreen() {
                "view-restore-symbolic"
            } else {
                "view-fullscreen-symbolic"
            });
            if let Some(editor) = weak.upgrade() {
                let hide = editor.state.borrow().settings.hide_panels_on_fullscreen;
                editor.show_panels(!(hide && window.is_fullscreen()));
            }
        });
        let weak = Rc::downgrade(&editor);
        editor.recent_popover.connect_show(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.refresh_recent_popover();
            }
        });
        let weak = Rc::downgrade(&editor);
        editor.window.connect_close_request(move |window| {
            if let Some(editor) = weak.upgrade() {
                if !window.is_fullscreen() && !window.is_maximized() {
                    let width = window.width().max(640) as u32;
                    let height = window.height().max(480) as u32;
                    editor.update_settings(|settings| {
                        settings.window_width = Some(width);
                        settings.window_height = Some(height);
                    });
                }
            }
            gtk::glib::Propagation::Proceed
        });
        let weak = Rc::downgrade(&editor);
        let picture_click = gtk::GestureClick::new();
        picture_click.set_button(gtk::gdk::BUTTON_PRIMARY);
        picture_click.connect_released(move |_, n_press, _, _| {
            if n_press == 2 {
                if let Some(editor) = weak.upgrade() {
                    let hidden = editor.panels_hidden.get();
                    editor.show_panels(hidden);
                }
            }
        });
        editor.picture.add_controller(picture_click);
        let weak = Rc::downgrade(&editor);
        let crop_drag = gtk::GestureDrag::new();
        crop_drag.set_button(gtk::gdk::BUTTON_PRIMARY);
        crop_drag.connect_drag_begin(move |_, x, y| {
            if let Some(editor) = weak.upgrade() {
                editor.crop_drag_start.set((x, y));
            }
        });
        let weak = Rc::downgrade(&editor);
        crop_drag.connect_drag_end(move |_, offset_x, offset_y| {
            if let Some(editor) = weak.upgrade() {
                editor.finish_crop_drag(offset_x, offset_y);
            }
        });
        editor.picture.add_controller(crop_drag);
        let weak = Rc::downgrade(&editor);
        let zoom_scroll =
            gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        zoom_scroll.connect_scroll(move |controller, _dx, dy| {
            if controller
                .current_event_state()
                .contains(gtk::gdk::ModifierType::CONTROL_MASK)
            {
                if let Some(editor) = weak.upgrade() {
                    editor.zoom_by(if dy < 0.0 { 1.15 } else { 1.0 / 1.15 });
                }
                return gtk::glib::Propagation::Stop;
            }
            gtk::glib::Propagation::Proceed
        });
        editor.picture.add_controller(zoom_scroll);
        let weak = Rc::downgrade(&editor);
        let shortcuts = gtk::EventControllerKey::new();
        shortcuts.set_propagation_phase(gtk::PropagationPhase::Capture);
        shortcuts.connect_key_pressed(move |_, key, _, modifiers| {
            let Some(editor) = weak.upgrade() else {
                return gtk::glib::Propagation::Proceed;
            };
            if modifiers.contains(gtk::gdk::ModifierType::CONTROL_MASK) && key == gtk::gdk::Key::p {
                editor.print_current();
                return gtk::glib::Propagation::Stop;
            }
            if key == gtk::gdk::Key::F10 || key == gtk::gdk::Key::h || key == gtk::gdk::Key::H {
                let hidden = editor.panels_hidden.get();
                editor.show_panels(hidden);
                return gtk::glib::Propagation::Stop;
            }
            match key {
                gtk::gdk::Key::F11 => {
                    editor.toggle_fullscreen();
                    gtk::glib::Propagation::Stop
                }
                gtk::gdk::Key::Escape => {
                    if editor.window.is_fullscreen() {
                        editor.window.unfullscreen();
                        gtk::glib::Propagation::Stop
                    } else if editor.panels_hidden.get() {
                        editor.show_panels(true);
                        gtk::glib::Propagation::Stop
                    } else {
                        gtk::glib::Propagation::Proceed
                    }
                }
                gtk::gdk::Key::Left
                    if editor.panels_hidden.get() || editor.window.is_fullscreen() =>
                {
                    editor.select_relative(-1);
                    gtk::glib::Propagation::Stop
                }
                gtk::gdk::Key::Right
                    if editor.panels_hidden.get() || editor.window.is_fullscreen() =>
                {
                    editor.select_relative(1);
                    gtk::glib::Propagation::Stop
                }
                _ => gtk::glib::Propagation::Proceed,
            }
        });
        editor.window.add_controller(shortcuts);
        let weak = Rc::downgrade(&editor);
        let drop_target = gtk::DropTarget::new(
            gtk::gdk::FileList::static_type(),
            gtk::gdk::DragAction::COPY,
        );
        drop_target.connect_drop(move |_, value, _, _| {
            let Ok(files) = value.get::<gtk::gdk::FileList>() else {
                return false;
            };
            let paths: Vec<PathBuf> = files
                .files()
                .iter()
                .filter_map(|file| file.path())
                .collect();
            if let Some(editor) = weak.upgrade() {
                editor.add_paths(paths);
            }
            true
        });
        editor.window.add_controller(drop_target);

        let weak = Rc::downgrade(&editor);
        editor.list.connect_row_selected(move |_, row| {
            if let (Some(row), Some(editor)) = (row, weak.upgrade()) {
                editor.select_index(row.index() as usize);
            }
        });

        let weak = Rc::downgrade(&editor);
        editor.resize_switch.connect_active_notify(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.update_resize_controls();
            }
        });
        let weak = Rc::downgrade(&editor);
        editor.force_exact_switch.connect_active_notify(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.update_resize_controls();
            }
        });
        let weak = Rc::downgrade(&editor);
        album_art_button.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.apply_album_art_preset();
            }
        });
        let weak = Rc::downgrade(&editor);
        editor.width_spin.connect_value_changed(move |spin| {
            if let Some(editor) = weak.upgrade() {
                editor.on_width_changed(spin.value());
            }
        });
        let weak = Rc::downgrade(&editor);
        editor.height_spin.connect_value_changed(move |spin| {
            if let Some(editor) = weak.upgrade() {
                editor.on_height_changed(spin.value());
            }
        });
        let weak = Rc::downgrade(&editor);
        editor.keep_aspect_switch.connect_active_notify(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.on_width_changed(editor.width_spin.value());
            }
        });
        let weak = Rc::downgrade(&editor);
        editor.crop_switch.connect_active_notify(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.update_crop_controls();
                editor.update_preview();
            }
        });
        let weak = Rc::downgrade(&editor);
        editor.crop_x_spin.connect_value_changed(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.on_crop_changed();
            }
        });
        let weak = Rc::downgrade(&editor);
        editor.crop_y_spin.connect_value_changed(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.on_crop_changed();
            }
        });
        let weak = Rc::downgrade(&editor);
        editor.crop_width_spin.connect_value_changed(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.on_crop_changed();
            }
        });
        let weak = Rc::downgrade(&editor);
        editor.crop_height_spin.connect_value_changed(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.on_crop_changed();
            }
        });
        let weak = Rc::downgrade(&editor);
        reset_crop_button.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.reset_crop_fields();
                editor.update_preview();
            }
        });

        let weak = Rc::downgrade(&editor);
        rotate_left.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.rotate(-1);
            }
        });
        let weak = Rc::downgrade(&editor);
        rotate_right.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.rotate(1);
            }
        });
        let weak = Rc::downgrade(&editor);
        rotate_180.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.rotate(2);
            }
        });
        let weak = Rc::downgrade(&editor);
        flip_h.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.transform.borrow_mut().flip_h ^= true;
                editor.reset_crop_fields();
                editor.update_preview();
            }
        });
        let weak = Rc::downgrade(&editor);
        flip_v.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.transform.borrow_mut().flip_v ^= true;
                editor.reset_crop_fields();
                editor.update_preview();
            }
        });
        let weak = Rc::downgrade(&editor);
        reset.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.reset_transform();
            }
        });

        let weak = Rc::downgrade(&editor);
        let format_for_quality = editor.format_dropdown.clone();
        editor.format_dropdown.connect_selected_notify(move |_| {
            if let Some(editor) = weak.upgrade() {
                let is_jpeg = format_for_quality.selected() == OutputFormat::Jpeg as u32;
                editor.quality_spin.set_sensitive(is_jpeg);
            }
        });
        let weak = Rc::downgrade(&editor);
        editor
            .preserve_metadata_switch
            .connect_active_notify(move |switch| {
                if let Some(editor) = weak.upgrade() {
                    editor.remove_gps_switch.set_sensitive(switch.is_active());
                }
            });

        editor.update_resize_controls();

        let weak = Rc::downgrade(&editor);
        editor.cancel_button.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                if let Some(flag) = editor.cancel_flag.borrow().as_ref() {
                    flag.store(true, Ordering::Relaxed);
                }
                editor.cancel_button.set_sensitive(false);
                editor.status.set_text("Cancelling export…");
            }
        });

        let weak = Rc::downgrade(&editor);
        let output_parent = window.clone();
        choose_output_button.connect_clicked(move |_| {
            let dialog = gtk::FileDialog::new();
            dialog.set_title("Choose export folder");
            dialog.set_modal(true);
            let weak = weak.clone();
            dialog.select_folder(
                Some(&output_parent),
                gio::Cancellable::NONE,
                move |result| {
                    let Ok(folder) = result else {
                        return;
                    };
                    let Some(path) = folder.path() else {
                        return;
                    };
                    if let Some(editor) = weak.upgrade() {
                        editor.remember_export_dir(&path);
                        editor.status.set_text("Export folder selected");
                    }
                },
            );
        });

        editor
    }

    fn open_files_dialog(self: &Rc<Self>) {
        let dialog = gtk::FileDialog::new();
        dialog.set_title("Open images");
        dialog.set_modal(true);
        if let Some(directory) = self
            .state
            .borrow()
            .last_open_dir
            .clone()
            .filter(|path| path.is_dir())
        {
            dialog.set_initial_folder(Some(&gio::File::for_path(directory)));
        }
        let weak = Rc::downgrade(self);
        dialog.open_multiple(Some(&self.window), gio::Cancellable::NONE, move |result| {
            let Ok(files) = result else {
                return;
            };
            let mut paths = Vec::new();
            for index in 0..files.n_items() {
                if let Some(path) = files
                    .item(index)
                    .and_then(|item| item.downcast::<gio::File>().ok())
                    .and_then(|file| file.path())
                {
                    paths.push(path);
                }
            }
            if let Some(editor) = weak.upgrade() {
                let first_dir = paths
                    .first()
                    .and_then(|path| path.parent())
                    .map(Path::to_path_buf);
                editor.remember_open_dir(first_dir.as_deref());
                editor.record_recent_files(&paths);
                editor.add_files(paths);
            }
        });
    }

    fn open_folder_dialog(self: &Rc<Self>) {
        let dialog = gtk::FileDialog::new();
        dialog.set_title("Open image folder");
        dialog.set_modal(true);
        if let Some(directory) = self
            .state
            .borrow()
            .last_open_dir
            .clone()
            .filter(|path| path.is_dir())
        {
            dialog.set_initial_folder(Some(&gio::File::for_path(directory)));
        }
        let weak = Rc::downgrade(self);
        dialog.select_folder(Some(&self.window), gio::Cancellable::NONE, move |result| {
            let Ok(folder) = result else {
                return;
            };
            let Some(path) = folder.path() else {
                return;
            };
            if let Some(editor) = weak.upgrade() {
                editor.remember_open_dir(Some(&path));
                editor.record_recent_folder(&path);
                let mut paths = Vec::new();
                collect_images(&path, &mut paths);
                paths.sort();
                editor.add_files(paths);
            }
        });
    }

    fn add_files(&self, paths: Vec<PathBuf>) {
        let mut added = 0usize;
        {
            let mut files = self.files.borrow_mut();
            for path in paths {
                if files.iter().any(|existing| existing == &path) {
                    continue;
                }
                files.push(path.clone());
                let row = gtk::ListBoxRow::new();
                let label = gtk::Label::new(Some(
                    &path
                        .file_name()
                        .map(|name| name.to_string_lossy().to_string())
                        .unwrap_or_else(|| path.display().to_string()),
                ));
                label.set_xalign(0.0);
                label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                label.set_margin_top(6);
                label.set_margin_bottom(6);
                label.set_margin_start(8);
                label.set_margin_end(8);
                row.set_child(Some(&label));
                row.set_tooltip_text(Some(&path.display().to_string()));
                self.list.append(&row);
                added += 1;
            }
        }
        if added > 0 {
            self.status.set_text(&format!(
                "Added {added} image{}",
                if added == 1 { "" } else { "s" }
            ));
            let active = !self.files.borrow().is_empty();
            self.export_button.set_sensitive(active);
            if self.list.selected_row().is_none() {
                if let Some(row) = self.list.row_at_index(0) {
                    self.list.select_row(Some(&row));
                }
            }
        }
    }

    fn add_paths(&self, paths: Vec<PathBuf>) {
        let mut images = Vec::new();
        let mut recent_files = Vec::new();
        let mut recent_folders = Vec::new();
        for path in paths {
            if path.is_dir() {
                recent_folders.push(path.clone());
                collect_images(&path, &mut images);
            } else if is_image_path(&path) {
                recent_files.push(path.clone());
                images.push(path);
            }
        }
        self.record_recent_files(&recent_files);
        for folder in recent_folders {
            self.record_recent_folder(&folder);
        }
        images.sort();
        images.dedup();
        if images.is_empty() {
            self.status.set_text("No supported image files in the drop");
        } else {
            self.add_files(images);
        }
    }

    fn select_index(&self, index: usize) {
        let Some(path) = self.files.borrow().get(index).cloned() else {
            return;
        };
        match image_ops::load_image(&path) {
            Ok(loaded) => {
                self.apply_loaded_image(loaded);
                self.status.set_text(&format!(
                    "{} — {}×{}",
                    path.display(),
                    self.current
                        .borrow()
                        .as_ref()
                        .map(|image| image.width())
                        .unwrap_or(0),
                    self.current
                        .borrow()
                        .as_ref()
                        .map(|image| image.height())
                        .unwrap_or(0)
                ));
            }
            Err(error) => {
                self.current.replace(None);
                self.picture.set_paintable(None::<&gtk::gdk::Texture>);
                self.zoom.replace(ZoomMode::Fit);
                self.update_zoom_label();
                self.metadata_label.set_text("No image selected");
                self.status.set_text(&error);
                self.show_error("Could not load image", &error);
            }
        }
    }

    fn select_relative(&self, delta: i32) {
        let count = self.files.borrow().len();
        if count == 0 {
            return;
        }
        let current = self.list.selected_row().map(|row| row.index()).unwrap_or(0);
        let next = (current + delta).rem_euclid(count as i32);
        if let Some(row) = self.list.row_at_index(next) {
            self.list.select_row(Some(&row));
        }
    }

    fn apply_loaded_image(&self, loaded: LoadedImage) {
        let LoadedImage { image, info } = loaded;
        self.metadata_label.set_text(&metadata_text(&info));
        self.current.replace(Some(Rc::new(image)));
        self.transform.replace(Transform::default());
        self.zoom.replace(ZoomMode::Fit);
        self.reset_crop_fields();
        self.set_dimensions(info.width, info.height);
        self.update_preview();
    }

    fn set_dimensions(&self, width: u32, height: u32) {
        self.updating_dimensions.set(true);
        self.width_spin.set_value(width as f64);
        self.height_spin.set_value(height as f64);
        self.updating_dimensions.set(false);
    }

    fn on_width_changed(&self, value: f64) {
        if self.updating_dimensions.get() || !self.keep_aspect_switch.is_active() {
            return;
        }
        let Some((source_width, source_height)) = self.source_dimensions() else {
            return;
        };
        let height = (value * source_height as f64 / source_width as f64)
            .round()
            .max(1.0);
        self.updating_dimensions.set(true);
        self.height_spin.set_value(height);
        self.updating_dimensions.set(false);
    }

    fn update_resize_controls(&self) {
        let resizing = self.resize_switch.is_active();
        let exact = self.force_exact_switch.is_active();
        self.width_spin.set_sensitive(resizing);
        self.height_spin.set_sensitive(resizing);
        self.force_exact_switch.set_sensitive(resizing);
        self.keep_aspect_switch.set_sensitive(resizing && !exact);
        self.fill_mode_dropdown.set_sensitive(resizing && exact);
    }

    fn update_crop_controls(&self) {
        let active = self.crop_switch.is_active();
        self.crop_x_spin.set_sensitive(active);
        self.crop_y_spin.set_sensitive(active);
        self.crop_width_spin.set_sensitive(active);
        self.crop_height_spin.set_sensitive(active);
    }

    fn on_crop_changed(&self) {
        if self.updating_crop.get() {
            return;
        }
        self.update_preview();
    }

    fn reset_crop_fields(&self) {
        self.updating_crop.set(true);
        self.crop_switch.set_active(false);
        if let Some((width, height)) = self.source_dimensions() {
            self.crop_x_spin.set_value(0.0);
            self.crop_y_spin.set_value(0.0);
            self.crop_width_spin.set_value(width as f64);
            self.crop_height_spin.set_value(height as f64);
        }
        self.updating_crop.set(false);
        self.update_crop_controls();
    }

    fn crop_rect(&self) -> Option<CropRect> {
        self.crop_switch.is_active().then(|| CropRect {
            x: self.crop_x_spin.value().round().max(0.0) as u32,
            y: self.crop_y_spin.value().round().max(0.0) as u32,
            width: self.crop_width_spin.value().round().max(1.0) as u32,
            height: self.crop_height_spin.value().round().max(1.0) as u32,
        })
    }

    fn finish_crop_drag(&self, offset_x: f64, offset_y: f64) {
        if !self.crop_switch.is_active() {
            return;
        }
        let Some((full_width, full_height)) = self.source_dimensions() else {
            return;
        };
        let current = self.crop_rect().unwrap_or(CropRect {
            x: 0,
            y: 0,
            width: full_width,
            height: full_height,
        });
        let current_x = current.x.min(full_width.saturating_sub(1));
        let current_y = current.y.min(full_height.saturating_sub(1));
        let current_width = current.width.min(full_width - current_x).max(1);
        let current_height = current.height.min(full_height - current_y).max(1);
        let widget_width = f64::from(self.picture.width());
        let widget_height = f64::from(self.picture.height());
        if widget_width <= 0.0 || widget_height <= 0.0 {
            return;
        }
        let image_width = f64::from(current_width);
        let image_height = f64::from(current_height);
        let scale = (widget_width / image_width).min(widget_height / image_height);
        if !scale.is_finite() || scale <= 0.0 {
            return;
        }
        let draw_width = image_width * scale;
        let draw_height = image_height * scale;
        let content_x = (widget_width - draw_width) / 2.0;
        let content_y = (widget_height - draw_height) / 2.0;
        let (start_x, start_y) = self.crop_drag_start.get();
        let end_x = start_x + offset_x;
        let end_y = start_y + offset_y;
        let map_x = |x: f64| ((x - content_x) / scale).clamp(0.0, image_width);
        let map_y = |y: f64| ((y - content_y) / scale).clamp(0.0, image_height);
        let start_x = map_x(start_x);
        let start_y = map_y(start_y);
        let end_x = map_x(end_x);
        let end_y = map_y(end_y);
        let min_x = start_x.min(end_x);
        let max_x = start_x.max(end_x);
        let min_y = start_y.min(end_y);
        let max_y = start_y.max(end_y);
        if max_x - min_x < 1.0 || max_y - min_y < 1.0 {
            return;
        }
        let local_x = (min_x.floor() as u32).min(current_width.saturating_sub(1));
        let local_y = (min_y.floor() as u32).min(current_height.saturating_sub(1));
        let local_width = ((max_x - min_x).round().max(1.0) as u32).min(current_width - local_x);
        let local_height = ((max_y - min_y).round().max(1.0) as u32).min(current_height - local_y);
        let new_x = (current_x + local_x).min(full_width.saturating_sub(1));
        let new_y = (current_y + local_y).min(full_height.saturating_sub(1));
        let new_width = local_width.min(full_width - new_x).max(1);
        let new_height = local_height.min(full_height - new_y).max(1);
        self.updating_crop.set(true);
        self.crop_x_spin.set_value(f64::from(new_x));
        self.crop_y_spin.set_value(f64::from(new_y));
        self.crop_width_spin.set_value(f64::from(new_width));
        self.crop_height_spin.set_value(f64::from(new_height));
        self.updating_crop.set(false);
        self.update_crop_controls();
        self.update_preview();
        self.status.set_text(&format!(
            "Crop selection: {}×{} at {},{}",
            new_width, new_height, new_x, new_y
        ));
    }

    fn show_panels(&self, visible: bool) {
        self.header_bar.set_visible(visible);
        self.left_panel.set_visible(visible);
        self.right_panel.set_visible(visible);
        self.left_separator.set_visible(visible);
        self.right_separator.set_visible(visible);
        self.status.set_visible(visible);
        self.panels_hidden.set(!visible);
    }

    fn toggle_fullscreen(&self) {
        if self.window.is_fullscreen() {
            self.window.unfullscreen();
        } else {
            self.window.fullscreen();
        }
    }

    fn apply_album_art_preset(&self) {
        self.resize_switch.set_active(true);
        self.force_exact_switch.set_active(true);
        self.set_dimensions(500, 500);
        let white = FillMode::ALL
            .iter()
            .position(|mode| *mode == FillMode::White)
            .unwrap_or(0) as u32;
        self.fill_mode_dropdown.set_selected(white);
        self.format_dropdown.set_selected(OutputFormat::Jpeg as u32);
        self.quality_spin.set_value(90.0);
        self.quality_spin.set_sensitive(true);
        self.update_resize_controls();
        self.status
            .set_text("Album art preset: 500×500 JPEG, fit and centered on a white canvas");
    }

    fn remember_open_dir(&self, directory: Option<&Path>) {
        let Some(directory) = directory else {
            return;
        };
        let mut state = self.state.borrow_mut();
        state.last_open_dir = Some(directory.to_path_buf());
        state.save();
    }

    fn remember_export_dir(&self, directory: &Path) {
        self.output_label.set_text(&directory.display().to_string());
        *self.output_dir.borrow_mut() = Some(directory.to_path_buf());
        let mut state = self.state.borrow_mut();
        state.last_export_dir = Some(directory.to_path_buf());
        state.save();
    }

    fn record_recent_files(&self, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        let mut state = self.state.borrow_mut();
        for path in paths.iter().rev() {
            state.recent_files.retain(|recent| recent != path);
            state.recent_files.insert(0, path.clone());
        }
        state.recent_files.truncate(12);
        state.save();
    }

    fn record_recent_folder(&self, folder: &Path) {
        let mut state = self.state.borrow_mut();
        state.recent_folders.retain(|recent| recent != folder);
        state.recent_folders.insert(0, folder.to_path_buf());
        state.recent_folders.truncate(8);
        state.save();
    }

    fn refresh_recent_popover(self: &Rc<Self>) {
        while let Some(child) = self.recent_box.first_child() {
            self.recent_box.remove(&child);
        }
        let (files, folders) = {
            let state = self.state.borrow();
            (state.recent_files.clone(), state.recent_folders.clone())
        };
        let has_files = !files.is_empty();
        if files.is_empty() && folders.is_empty() {
            let label = gtk::Label::new(Some("No recent files or folders"));
            label.add_css_class("dim-label");
            self.recent_box.append(&label);
            return;
        }
        if !files.is_empty() {
            let heading = gtk::Label::new(Some("Recent files"));
            heading.set_xalign(0.0);
            heading.add_css_class("heading");
            self.recent_box.append(&heading);
            for path in files {
                let label = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(str::to_string)
                    .unwrap_or_else(|| path.display().to_string());
                let button = gtk::Button::with_label(&label);
                button.add_css_class("flat");
                button.set_halign(gtk::Align::Fill);
                button.set_tooltip_text(Some(&path.display().to_string()));
                let weak = Rc::downgrade(self);
                button.connect_clicked(move |_| {
                    if let Some(editor) = weak.upgrade() {
                        editor.recent_popover.popdown();
                        editor.open_recent_file(path.clone());
                    }
                });
                self.recent_box.append(&button);
            }
        }
        if !folders.is_empty() {
            if has_files {
                self.recent_box
                    .append(&gtk::Separator::new(gtk::Orientation::Horizontal));
            }
            let heading = gtk::Label::new(Some("Recent folders"));
            heading.set_xalign(0.0);
            heading.add_css_class("heading");
            self.recent_box.append(&heading);
            for path in folders {
                let label = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(str::to_string)
                    .unwrap_or_else(|| path.display().to_string());
                let button = gtk::Button::with_label(&label);
                button.add_css_class("flat");
                button.set_halign(gtk::Align::Fill);
                button.set_tooltip_text(Some(&path.display().to_string()));
                let weak = Rc::downgrade(self);
                button.connect_clicked(move |_| {
                    if let Some(editor) = weak.upgrade() {
                        editor.recent_popover.popdown();
                        editor.open_recent_folder(path.clone());
                    }
                });
                self.recent_box.append(&button);
            }
        }
    }

    fn open_recent_file(&self, path: PathBuf) {
        if !path.is_file() {
            self.state
                .borrow_mut()
                .recent_files
                .retain(|recent| recent != &path);
            self.state.borrow().save();
            self.status.set_text("Recent file no longer exists");
            return;
        }
        self.record_recent_files(std::slice::from_ref(&path));
        self.add_files(vec![path]);
    }

    fn open_recent_folder(&self, path: PathBuf) {
        if !path.is_dir() {
            self.state
                .borrow_mut()
                .recent_folders
                .retain(|recent| recent != &path);
            self.state.borrow().save();
            self.status.set_text("Recent folder no longer exists");
            return;
        }
        self.record_recent_folder(&path);
        self.remember_open_dir(Some(&path));
        let mut paths = Vec::new();
        collect_images(&path, &mut paths);
        paths.sort();
        if paths.is_empty() {
            self.status.set_text("No supported image files in folder");
        } else {
            self.add_files(paths);
        }
    }

    fn on_height_changed(&self, value: f64) {
        if self.updating_dimensions.get() || !self.keep_aspect_switch.is_active() {
            return;
        }
        let Some((source_width, source_height)) = self.source_dimensions() else {
            return;
        };
        let width = (value * source_width as f64 / source_height as f64)
            .round()
            .max(1.0);
        self.updating_dimensions.set(true);
        self.width_spin.set_value(width);
        self.updating_dimensions.set(false);
    }

    fn source_dimensions(&self) -> Option<(u32, u32)> {
        let current = self.current.borrow();
        let image = current.as_ref()?;
        let mut width = image.width();
        let mut height = image.height();
        if self.transform.borrow().rotate_90 % 2 == 1 {
            std::mem::swap(&mut width, &mut height);
        }
        Some((width, height))
    }

    fn rotate(&self, delta: i32) {
        let mut transform = self.transform.borrow_mut();
        let current = transform.rotate_90 as i32;
        transform.rotate_90 = (current + delta).rem_euclid(4) as u8;
        drop(transform);
        self.reset_crop_fields();
        self.update_preview();
    }

    fn reset_transform(&self) {
        self.transform.replace(Transform::default());
        self.reset_crop_fields();
        if let Some((width, height)) = self.source_dimensions() {
            self.set_dimensions(width, height);
        }
        self.update_preview();
    }

    fn set_zoom_fit(&self) {
        self.zoom.replace(ZoomMode::Fit);
        self.update_preview();
    }

    fn set_zoom_actual(&self) {
        self.zoom.replace(ZoomMode::Percent(1.0));
        self.update_preview();
    }

    fn zoom_by(&self, factor: f64) {
        let current = match *self.zoom.borrow() {
            ZoomMode::Fit => 1.0,
            ZoomMode::Percent(percent) => percent,
        };
        let next = (current * factor).clamp(0.1, 8.0);
        self.zoom.replace(ZoomMode::Percent(next));
        self.update_preview();
    }

    fn update_zoom_label(&self) {
        let text = match *self.zoom.borrow() {
            ZoomMode::Fit => "Zoom: Fit".to_string(),
            ZoomMode::Percent(percent) => format!("Zoom: {:.0}%", percent * 100.0),
        };
        self.zoom_label.set_text(&text);
    }

    fn update_preview(&self) {
        let current = self.current.borrow().clone();
        self.preview_stack.set_visible_child_name(if current.is_some() {
            "image"
        } else {
            "empty"
        });
        let Some(current) = current else {
            self.picture.set_paintable(None::<&gtk::gdk::Texture>);
            return;
        };
        let transform = *self.transform.borrow();
        let mut image = (*current).clone();
        for _ in 0..(transform.rotate_90 % 4) {
            image = image.rotate90();
        }
        if transform.flip_h {
            image = image.fliph();
        }
        if transform.flip_v {
            image = image.flipv();
        }
        if let Some(crop) = self.crop_rect() {
            image = image_ops::apply_crop(&image, crop);
        }
        let zoom = *self.zoom.borrow();
        let preview = match zoom {
            ZoomMode::Fit => {
                self.picture.set_content_fit(gtk::ContentFit::Contain);
                self.picture.set_can_shrink(true);
                self.picture.set_size_request(-1, -1);
                image.thumbnail(1400, 1000)
            }
            ZoomMode::Percent(percent) => {
                let percent = percent.clamp(0.1, 8.0);
                let width = ((image.width() as f64) * percent).round().max(1.0) as u32;
                let height = ((image.height() as f64) * percent).round().max(1.0) as u32;
                self.picture.set_content_fit(gtk::ContentFit::Contain);
                self.picture.set_can_shrink(false);
                self.picture.set_size_request(width as i32, height as i32);
                if width == image.width() && height == image.height() {
                    image
                } else if width > 6000 || height > 6000 {
                    image.thumbnail(6000, 6000)
                } else {
                    image.resize_exact(width, height, image::imageops::FilterType::Lanczos3)
                }
            }
        };
        if let Some(texture) = texture_from_image(&preview) {
            self.picture.set_paintable(Some(&texture));
        }
        self.update_zoom_label();
    }

    fn printable_image(&self) -> Option<DynamicImage> {
        let current = self.current.borrow().clone()?;
        let transform = *self.transform.borrow();
        let mut image = (*current).clone();
        for _ in 0..(transform.rotate_90 % 4) {
            image = image.rotate90();
        }
        if transform.flip_h {
            image = image.fliph();
        }
        if transform.flip_v {
            image = image.flipv();
        }
        if let Some(crop) = self.crop_rect() {
            image = image_ops::apply_crop(&image, crop);
        }
        if image.width() > 3000 || image.height() > 3000 {
            image = image.thumbnail(3000, 3000);
        }
        Some(image)
    }

    fn print_current(self: &Rc<Self>) {
        let Some(image) = self.printable_image() else {
            self.status.set_text("No image to print");
            return;
        };
        let rgb = image.to_rgb8();
        let width = rgb.width() as i32;
        let height = rgb.height() as i32;
        let Some(stride) = gtk::cairo::Format::Rgb24
            .stride_for_width(width as u32)
            .ok()
        else {
            self.status.set_text("Could not prepare image for printing");
            return;
        };
        let mut data = vec![0u8; stride as usize * height as usize];
        for (y, row) in rgb.rows().enumerate() {
            let offset = y * stride as usize;
            for (x, pixel) in row.enumerate() {
                let index = offset + x * 4;
                data[index] = pixel[2];
                data[index + 1] = pixel[1];
                data[index + 2] = pixel[0];
            }
        }
        let Ok(surface) = gtk::cairo::ImageSurface::create_for_data(
            data,
            gtk::cairo::Format::Rgb24,
            width,
            height,
            stride,
        ) else {
            self.status.set_text("Could not prepare image for printing");
            return;
        };
        let surface = Rc::new(surface);
        let image_width = f64::from(width);
        let image_height = f64::from(height);

        let operation = gtk::PrintOperation::new();
        operation.set_unit(gtk::Unit::Points);
        operation.set_n_pages(1);
        operation.connect_draw_page(move |_, context, _| {
            let cr = context.cairo_context();
            let page_width = context.width();
            let page_height = context.height();
            let margin = 36.0;
            let available_width = (page_width - margin * 2.0).max(1.0);
            let available_height = (page_height - margin * 2.0).max(1.0);
            let scale = (available_width / image_width).min(available_height / image_height);
            let draw_width = image_width * scale;
            let draw_height = image_height * scale;
            let x = (page_width - draw_width) / 2.0;
            let y = (page_height - draw_height) / 2.0;
            let _ = cr.save();
            cr.translate(x, y);
            cr.scale(scale, scale);
            if cr.set_source_surface(surface.as_ref(), 0.0, 0.0).is_ok() {
                let _ = cr.paint();
            }
            let _ = cr.restore();
        });

        self.status.set_text("Opening print dialog…");
        match operation.run(gtk::PrintOperationAction::PrintDialog, Some(&self.window)) {
            Ok(gtk::PrintOperationResult::Error) => {
                let message = operation
                    .error()
                    .map(|error| error.to_string())
                    .unwrap_or_else(|| "Unknown print error".to_string());
                self.status.set_text(&format!("Print failed: {message}"));
                self.show_error("Print failed", &message);
            }
            Ok(gtk::PrintOperationResult::Apply) => {
                self.status.set_text("Printed image");
            }
            Ok(_) => {
                self.status.set_text("Print cancelled");
            }
            Err(error) => {
                self.status.set_text(&format!("Print failed: {error}"));
                self.show_error("Print failed", &error.to_string());
            }
        }
    }

    fn export_options(&self) -> ExportOptions {
        let format = OutputFormat::ALL
            .get(self.format_dropdown.selected() as usize)
            .copied()
            .unwrap_or(OutputFormat::Jpeg);
        let transform = *self.transform.borrow();
        let resizing = self.resize_switch.is_active();
        let filter = Filter::ALL
            .get(self.filter_dropdown.selected() as usize)
            .copied()
            .unwrap_or(Filter::Lanczos3);
        let fill_mode = FillMode::ALL
            .get(self.fill_mode_dropdown.selected() as usize)
            .copied()
            .unwrap_or(FillMode::Stretch);
        ExportOptions {
            width: resizing.then(|| self.width_spin.value().round().max(1.0) as u32),
            height: resizing.then(|| self.height_spin.value().round().max(1.0) as u32),
            keep_aspect: self.keep_aspect_switch.is_active(),
            force_exact: resizing && self.force_exact_switch.is_active(),
            fill_mode,
            filter,
            rotate_90: transform.rotate_90,
            flip_h: transform.flip_h,
            flip_v: transform.flip_v,
            format,
            quality: self.quality_spin.value().round().clamp(1.0, 100.0) as u8,
            preserve_metadata: self.preserve_metadata_switch.is_active(),
            remove_gps: self.remove_gps_switch.is_active(),
            crop: self.crop_rect(),
        }
    }

    fn export_single(self: &Rc<Self>, source: PathBuf) {
        let options = self.export_options();
        let stem = source
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("image");
        let name = format!("{stem}.{}", options.format.extension());
        let dialog = gtk::FileDialog::new();
        dialog.set_title("Export image");
        dialog.set_modal(true);
        dialog.set_initial_name(Some(&name));
        if let Some(directory) = self
            .output_dir
            .borrow()
            .clone()
            .or_else(|| self.state.borrow().last_export_dir.clone())
            .or_else(|| self.state.borrow().last_open_dir.clone())
            .filter(|path| path.is_dir())
        {
            dialog.set_initial_folder(Some(&gio::File::for_path(directory)));
        }
        let weak = Rc::downgrade(self);
        dialog.save(Some(&self.window), gio::Cancellable::NONE, move |result| {
            let Ok(file) = result else {
                return;
            };
            let Some(mut target) = file.path() else {
                return;
            };
            let Some(editor) = weak.upgrade() else {
                return;
            };
            let mut options = options;
            let extension = target
                .extension()
                .and_then(|extension| extension.to_str())
                .map(str::to_ascii_lowercase);
            match extension.as_deref().and_then(OutputFormat::from_extension) {
                Some(format) => options.format = format,
                None => {
                    target.set_extension(options.format.extension());
                }
            }
            if let Some(parent) = target.parent() {
                editor.remember_export_dir(parent);
            }
            editor.export_one(source, target, options);
        });
    }

    fn export_one(self: &Rc<Self>, source: PathBuf, target: PathBuf, options: ExportOptions) {
        let (sender, receiver) = mpsc::channel::<Result<(), String>>();
        let export_button = self.export_button.clone();
        let header_export_button = self.header_export_button.clone();
        let status = self.status.clone();
        export_button.set_sensitive(false);
        header_export_button.set_sensitive(false);
        status.set_text(&format!("Exporting {}…", target.display()));
        let status_target = target.clone();
        std::thread::spawn(move || {
            let result = image_ops::export_image(&source, &target, &options)
                .map_err(|error| format!("{}: {error}", source.display()));
            let _ = sender.send(result);
        });
        gtk::glib::timeout_add_local(Duration::from_millis(100), move || {
            match receiver.try_recv() {
                Ok(Ok(())) => {
                    export_button.set_sensitive(true);
                    header_export_button.set_sensitive(true);
                    status.set_text(&format!("Exported {}", status_target.display()));
                    gtk::glib::ControlFlow::Break
                }
                Ok(Err(error)) => {
                    export_button.set_sensitive(true);
                    header_export_button.set_sensitive(true);
                    status.set_text(&format!("Export failed: {error}"));
                    gtk::glib::ControlFlow::Break
                }
                Err(mpsc::TryRecvError::Empty) => gtk::glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => {
                    export_button.set_sensitive(true);
                    header_export_button.set_sensitive(true);
                    status.set_text("Export failed");
                    gtk::glib::ControlFlow::Break
                }
            }
        });
    }

    fn export_all(self: &Rc<Self>) {
        let files = self.files.borrow().clone();
        if files.is_empty() {
            self.show_error("Nothing to export", "Open at least one image first.");
            return;
        }
        if files.len() == 1 {
            if let Some(source) = files.into_iter().next() {
                self.export_single(source);
            }
            return;
        }
        let Some(output_dir) = self.output_dir.borrow().clone() else {
            self.show_error("Choose an export folder", "Set an output folder first.");
            return;
        };
        let options = self.export_options();
        let pattern = self.state.borrow().settings.filename_pattern.clone();
        let total = files.len();
        let (sender, receiver) = mpsc::channel::<BatchEvent>();
        let thread_dir = output_dir.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        *self.cancel_flag.borrow_mut() = Some(cancel.clone());
        self.export_button.set_sensitive(false);
        self.header_export_button.set_sensitive(false);
        self.export_progress.set_fraction(0.0);
        self.export_progress.set_visible(true);
        self.cancel_button.set_visible(true);
        self.cancel_button.set_sensitive(true);
        self.status.set_text(&format!(
            "Exporting {total} image{}…",
            if total == 1 { "" } else { "s" }
        ));

        std::thread::spawn(move || {
            let mut cancelled = false;
            for (index, source) in files.into_iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    break;
                }
                let error =
                    image_ops::export_batch_item(&source, &thread_dir, &options, &pattern, index)
                        .err()
                        .map(|error| format!("{}: {error}", source.display()));
                let _ = sender.send(BatchEvent::Item {
                    success: error.is_none(),
                    error,
                });
            }
            let _ = sender.send(BatchEvent::Done { cancelled });
        });

        let weak = Rc::downgrade(self);
        let status_dir = output_dir.clone();
        let mut completed = 0usize;
        let mut exported = 0usize;
        let mut errors = Vec::new();
        gtk::glib::timeout_add_local(Duration::from_millis(100), move || {
            let Some(editor) = weak.upgrade() else {
                return gtk::glib::ControlFlow::Break;
            };
            loop {
                match receiver.try_recv() {
                    Ok(BatchEvent::Item { success, error }) => {
                        completed += 1;
                        if success {
                            exported += 1;
                        } else if let Some(error) = error {
                            errors.push(error);
                        }
                        editor
                            .export_progress
                            .set_fraction(completed as f64 / total as f64);
                        editor
                            .status
                            .set_text(&format!("Exporting {completed} of {total}…"));
                    }
                    Ok(BatchEvent::Done { cancelled }) => {
                        editor.export_progress.set_visible(false);
                        editor.cancel_button.set_visible(false);
                        editor.cancel_button.set_sensitive(true);
                        editor.export_button.set_sensitive(true);
                        editor.header_export_button.set_sensitive(true);
                        *editor.cancel_flag.borrow_mut() = None;
                        if cancelled {
                            editor.status.set_text(&format!(
                                "Export cancelled after {completed} of {total} images ({exported} exported)"
                            ));
                        } else if errors.is_empty() {
                            editor.status.set_text(&format!(
                                "Exported {exported} image{} to {}",
                                if exported == 1 { "" } else { "s" },
                                status_dir.display()
                            ));
                        } else {
                            editor.status.set_text(&format!(
                                "Exported {exported}; {} failed. {}",
                                errors.len(),
                                errors[0]
                            ));
                            for error in errors.iter().skip(1) {
                                eprintln!("{error}");
                            }
                        }
                        return gtk::glib::ControlFlow::Break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        editor.export_progress.set_visible(false);
                        editor.cancel_button.set_visible(false);
                        editor.cancel_button.set_sensitive(true);
                        editor.export_button.set_sensitive(true);
                        editor.header_export_button.set_sensitive(true);
                        *editor.cancel_flag.borrow_mut() = None;
                        editor.status.set_text("Export failed");
                        return gtk::glib::ControlFlow::Break;
                    }
                }
            }
            gtk::glib::ControlFlow::Continue
        });
    }

    fn show_error(&self, heading: &str, message: &str) {
        let dialog = adw::AlertDialog::builder()
            .heading(heading)
            .body(message)
            .build();
        dialog.add_response("close", "Close");
        dialog.set_default_response(Some("close"));
        dialog.set_close_response("close");
        dialog.present(Some(&self.window));
    }

    fn update_settings(&self, update: impl FnOnce(&mut AppSettings)) {
        let mut state = self.state.borrow_mut();
        update(&mut state.settings);
        state.save();
    }

    fn set_custom_theme(&self, path: Option<PathBuf>) -> bool {
        let provider = load_custom_theme(path.as_deref());
        if path.is_some() && provider.is_none() {
            return false;
        }
        if let Some(display) = gtk::gdk::Display::default() {
            if let Some(provider) = self.custom_css_provider.borrow().as_ref() {
                gtk::style_context_remove_provider_for_display(&display, provider);
            }
        }
        *self.custom_css_provider.borrow_mut() = provider;
        self.update_settings(|settings| settings.custom_theme_file = path);
        self.refresh_system_overlay();
        true
    }

    fn refresh_system_overlay(&self) {
        let display = gtk::gdk::Display::default();
        let active = self.state.borrow().settings.theme == "system"
            && self.custom_css_provider.borrow().is_none();
        let css = if active {
            let theme_name = self.interface_settings.string("gtk-theme");
            system_theme_overlay(&theme_name, adw::StyleManager::default().is_dark())
        } else {
            None
        };
        let Some(display) = display else { return };
        if let Some(previous) = self.system_overlay_provider.borrow_mut().take() {
            gtk::style_context_remove_provider_for_display(&display, &previous);
        }
        if let Some(css) = css {
            let provider = gtk::CssProvider::new();
            provider.load_from_string(&css);
            gtk::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            *self.system_overlay_provider.borrow_mut() = Some(provider);
        }
    }

    fn show_settings(self: &Rc<Self>) {
        if let Some(window) = self.settings_window.borrow().as_ref() {
            window.present();
            return;
        }
        let settings = self.state.borrow().settings.clone();
        let window = adw::Window::builder()
            .transient_for(&self.window)
            .title("Settings")
            .default_width(560)
            .default_height(680)
            .build();
        let header = adw::HeaderBar::new();
        let title = adw::WindowTitle::new("Settings", "");
        header.set_title_widget(Some(&title));
        let page = adw::PreferencesPage::new();

        let export_group = adw::PreferencesGroup::new();
        export_group.set_title("Export defaults");

        let format_labels: Vec<&str> = OutputFormat::ALL
            .iter()
            .map(|format| format.label())
            .collect();
        let format_dropdown = gtk::DropDown::from_strings(&format_labels);
        format_dropdown.set_selected(settings.default_format);
        format_dropdown.set_valign(gtk::Align::Center);
        let format_row = adw::ActionRow::new();
        format_row.set_title("Default format");
        format_row.add_suffix(&format_dropdown);
        export_group.add(&format_row);

        let quality_spin = gtk::SpinButton::with_range(1.0, 100.0, 1.0);
        quality_spin.set_digits(0);
        quality_spin.set_numeric(true);
        quality_spin.set_value(f64::from(settings.default_quality));
        quality_spin.set_valign(gtk::Align::Center);
        let quality_row = adw::ActionRow::new();
        quality_row.set_title("Default JPEG quality");
        quality_row.add_suffix(&quality_spin);
        export_group.add(&quality_row);

        let filter_labels: Vec<&str> = Filter::ALL.iter().map(|filter| filter.label()).collect();
        let filter_dropdown = gtk::DropDown::from_strings(&filter_labels);
        filter_dropdown.set_selected(settings.default_filter);
        filter_dropdown.set_valign(gtk::Align::Center);
        let filter_row = adw::ActionRow::new();
        filter_row.set_title("Default resampling filter");
        filter_row.add_suffix(&filter_dropdown);
        export_group.add(&filter_row);

        let fill_labels: Vec<&str> = FillMode::ALL.iter().map(|mode| mode.label()).collect();
        let fill_dropdown = gtk::DropDown::from_strings(&fill_labels);
        fill_dropdown.set_selected(settings.default_fill_mode);
        fill_dropdown.set_valign(gtk::Align::Center);
        let fill_row = adw::ActionRow::new();
        fill_row.set_title("Default exact-size mode");
        fill_row.add_suffix(&fill_dropdown);
        export_group.add(&fill_row);

        let pattern_entry = gtk::Entry::new();
        pattern_entry.set_text(&settings.filename_pattern);
        pattern_entry.set_width_chars(24);
        pattern_entry.set_valign(gtk::Align::Center);
        pattern_entry.set_placeholder_text(Some("{name}-{width}x{height}.{ext}"));
        let pattern_row = adw::ActionRow::new();
        pattern_row.set_title("Batch filename pattern");
        pattern_row.set_subtitle("{name} {width} {height} {index} {ext}");
        pattern_row.add_suffix(&pattern_entry);
        export_group.add(&pattern_row);

        let preserve_row = adw::SwitchRow::new();
        preserve_row.set_title("Preserve EXIF metadata");
        preserve_row.set_active(settings.preserve_metadata);
        export_group.add(&preserve_row);

        let remove_gps_row = adw::SwitchRow::new();
        remove_gps_row.set_title("Remove GPS location");
        remove_gps_row.set_active(settings.remove_gps);
        remove_gps_row.set_sensitive(settings.preserve_metadata);
        export_group.add(&remove_gps_row);
        page.add(&export_group);

        let appearance_group = adw::PreferencesGroup::new();
        appearance_group.set_title("Appearance");
        let theme_dropdown = gtk::DropDown::from_strings(&["System", "Light", "Dark"]);
        theme_dropdown.set_selected(match settings.theme.as_str() {
            "light" => 1,
            "dark" => 2,
            _ => 0,
        });
        theme_dropdown.set_valign(gtk::Align::Center);
        let theme_row = adw::ActionRow::new();
        theme_row.set_title("Window theme");
        theme_row.set_subtitle(
            "System matches bundled Sweet/Space-dark themes unless a custom CSS theme is set",
        );
        theme_row.add_suffix(&theme_dropdown);
        appearance_group.add(&theme_row);
        let custom_theme_row = adw::ActionRow::new();
        custom_theme_row.set_title("Custom CSS theme");
        custom_theme_row.set_subtitle(
            &settings
                .custom_theme_file
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "Not set".to_string()),
        );
        let choose_custom_button = gtk::Button::with_label("Choose…");
        let clear_custom_button = gtk::Button::with_label("Clear");
        clear_custom_button.set_sensitive(settings.custom_theme_file.is_some());
        let custom_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        custom_buttons.set_valign(gtk::Align::Center);
        custom_buttons.append(&clear_custom_button);
        custom_buttons.append(&choose_custom_button);
        custom_theme_row.add_suffix(&custom_buttons);
        appearance_group.add(&custom_theme_row);
        page.add(&appearance_group);

        let viewer_group = adw::PreferencesGroup::new();
        viewer_group.set_title("Viewer");
        let hide_fullscreen_row = adw::SwitchRow::new();
        hide_fullscreen_row.set_title("Hide panels on fullscreen");
        hide_fullscreen_row.set_active(settings.hide_panels_on_fullscreen);
        viewer_group.add(&hide_fullscreen_row);
        page.add(&viewer_group);

        let defaults_group = adw::PreferencesGroup::new();
        defaults_group.set_title("Default applications");
        let image_viewer_row = adw::ActionRow::new();
        image_viewer_row.set_title("Default image viewer");
        image_viewer_row.set_subtitle(&image_viewer_default_subtitle());
        let make_default_button = gtk::Button::with_label("Set as Default");
        make_default_button.set_valign(gtk::Align::Center);
        image_viewer_row.add_suffix(&make_default_button);
        let image_viewer_row_for_button = image_viewer_row.clone();
        make_default_button.connect_clicked(move |_| match set_auriga_as_default_image_viewer() {
            Ok(_) => image_viewer_row_for_button.set_subtitle("Currently: Auriga"),
            Err(error) => {
                image_viewer_row_for_button.set_subtitle(&format!("Could not set default: {error}"))
            }
        });
        defaults_group.add(&image_viewer_row);
        page.add(&defaults_group);

        let about_group = adw::PreferencesGroup::new();
        about_group.set_title("About");
        let about_row = adw::ActionRow::new();
        about_row.set_title("Auriga");
        about_row.set_subtitle(&format!("Version {}", env!("CARGO_PKG_VERSION")));
        let about_button = gtk::Button::with_label("About…");
        about_button.set_valign(gtk::Align::Center);
        about_row.add_suffix(&about_button);
        about_group.add(&about_row);
        page.add(&about_group);

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&page));
        window.set_content(Some(&toolbar));

        let weak = Rc::downgrade(self);
        format_dropdown.connect_selected_notify(move |dropdown| {
            if let Some(editor) = weak.upgrade() {
                let index = dropdown.selected();
                editor.update_settings(|settings| settings.default_format = index);
                editor.format_dropdown.set_selected(index);
                editor
                    .quality_spin
                    .set_sensitive(index == OutputFormat::Jpeg as u32);
            }
        });
        let weak = Rc::downgrade(self);
        quality_spin.connect_value_changed(move |spin| {
            if let Some(editor) = weak.upgrade() {
                let quality = spin.value().round().clamp(1.0, 100.0) as u8;
                editor.update_settings(|settings| settings.default_quality = quality);
                editor.quality_spin.set_value(f64::from(quality));
            }
        });
        let weak = Rc::downgrade(self);
        filter_dropdown.connect_selected_notify(move |dropdown| {
            if let Some(editor) = weak.upgrade() {
                let index = dropdown.selected();
                editor.update_settings(|settings| settings.default_filter = index);
                editor.filter_dropdown.set_selected(index);
            }
        });
        let weak = Rc::downgrade(self);
        fill_dropdown.connect_selected_notify(move |dropdown| {
            if let Some(editor) = weak.upgrade() {
                let index = dropdown.selected();
                editor.update_settings(|settings| settings.default_fill_mode = index);
                editor.fill_mode_dropdown.set_selected(index);
            }
        });
        let weak = Rc::downgrade(self);
        pattern_entry.connect_changed(move |entry| {
            if let Some(editor) = weak.upgrade() {
                let pattern = entry.text().to_string();
                editor.update_settings(|settings| settings.filename_pattern = pattern);
            }
        });
        let weak = Rc::downgrade(self);
        let gps_row = remove_gps_row.clone();
        preserve_row.connect_active_notify(move |row| {
            if let Some(editor) = weak.upgrade() {
                let active = row.is_active();
                editor.update_settings(|settings| settings.preserve_metadata = active);
                editor.preserve_metadata_switch.set_active(active);
                gps_row.set_sensitive(active);
            }
        });
        let weak = Rc::downgrade(self);
        remove_gps_row.connect_active_notify(move |row| {
            if let Some(editor) = weak.upgrade() {
                let active = row.is_active();
                editor.update_settings(|settings| settings.remove_gps = active);
                editor.remove_gps_switch.set_active(active);
            }
        });
        let weak = Rc::downgrade(self);
        theme_dropdown.connect_selected_notify(move |dropdown| {
            if let Some(editor) = weak.upgrade() {
                let theme = match dropdown.selected() {
                    1 => "light",
                    2 => "dark",
                    _ => "system",
                };
                editor.update_settings(|settings| settings.theme = theme.to_string());
                apply_theme(theme);
                editor.refresh_system_overlay();
            }
        });
        let weak = Rc::downgrade(self);
        let row_for_choose = custom_theme_row.clone();
        let clear_for_choose = clear_custom_button.clone();
        let settings_parent = window.clone();
        choose_custom_button.connect_clicked(move |_| {
            let dialog = gtk::FileDialog::new();
            dialog.set_title("Choose custom CSS theme");
            dialog.set_modal(true);
            let weak = weak.clone();
            let row = row_for_choose.clone();
            let clear = clear_for_choose.clone();
            dialog.open(
                Some(&settings_parent),
                gio::Cancellable::NONE,
                move |result| {
                    let Ok(file) = result else {
                        return;
                    };
                    let Some(path) = file.path() else {
                        return;
                    };
                    let Some(editor) = weak.upgrade() else {
                        return;
                    };
                    if editor.set_custom_theme(Some(path.clone())) {
                        row.set_subtitle(&path.display().to_string());
                        clear.set_sensitive(true);
                        editor
                            .status
                            .set_text(&format!("Loaded custom theme {}", path.display()));
                    } else {
                        row.set_subtitle("Could not load file");
                        editor.status.set_text("Could not load custom theme");
                    }
                },
            );
        });
        let weak = Rc::downgrade(self);
        let row_for_clear = custom_theme_row.clone();
        let clear_button_self = clear_custom_button.clone();
        clear_custom_button.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.set_custom_theme(None);
                row_for_clear.set_subtitle("Not set");
                clear_button_self.set_sensitive(false);
                editor.status.set_text("Custom theme cleared");
            }
        });
        let weak = Rc::downgrade(self);
        hide_fullscreen_row.connect_active_notify(move |row| {
            if let Some(editor) = weak.upgrade() {
                let active = row.is_active();
                editor.update_settings(|settings| {
                    settings.hide_panels_on_fullscreen = active;
                });
            }
        });
        let weak = Rc::downgrade(self);
        about_button.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.show_about();
            }
        });
        let weak = Rc::downgrade(self);
        window.connect_close_request(move |_| {
            if let Some(editor) = weak.upgrade() {
                *editor.settings_window.borrow_mut() = None;
            }
            gtk::glib::Propagation::Proceed
        });

        self.settings_window.replace(Some(window.clone()));
        window.present();
    }

    fn show_about(&self) {
        let dialog = adw::AboutWindow::builder()
            .transient_for(&self.window)
            .modal(true)
            .application_name("Auriga")
            .application_icon("org.siriusos.Auriga")
            .version(env!("CARGO_PKG_VERSION"))
            .developer_name("Sirius OS")
            .copyright("© 2026 Sirius OS contributors")
            .comments("Native photo resizer, converter, and viewer for Sirius OS\nGTK 4 · libadwaita · Rust")
            .website("https://github.com/jonathonp3/sirius-os-photo")
            .license_type(gtk::License::MitX11)
            .build();
        dialog.present();
    }

    fn show_shortcuts(&self) {
        let dialog = adw::AlertDialog::builder()
            .heading("Keyboard shortcuts")
            .body(
                "F10 or H — hide / show panels\n\
                 F11 — toggle fullscreen\n\
                 Esc — leave fullscreen, or restore hidden panels\n\
                 Left / Right — previous / next image (panel-hidden or fullscreen)\n\
                 Ctrl+P — print the current image\n\
                 Ctrl+scroll — zoom in / out\n\
                 Double-click the photo — hide / show panels\n\
                 When zoomed: scroll to pan; use the zoom-out, Fit, 100%, and zoom-in buttons",
            )
            .build();
        dialog.add_response("close", "Close");
        dialog.set_default_response(Some("close"));
        dialog.set_close_response("close");
        dialog.present(Some(&self.window));
    }

    fn show_supported_formats(&self) {
        let dialog = adw::AlertDialog::builder()
            .heading("Supported formats")
            .body(
                "Open: JPEG, PNG, WebP, TIFF, BMP, GIF, TGA, HEIC, HEIF, AVIF\n\n\
                 Export: JPEG, PNG, WebP (lossless), TIFF, BMP\n\n\
                 HEIC/HEIF (Apple) and AVIF are read-only inputs. Open them and \
                 export to JPEG, PNG, WebP, TIFF, or BMP to convert.",
            )
            .build();
        dialog.add_response("close", "Close");
        dialog.set_default_response(Some("close"));
        dialog.set_close_response("close");
        dialog.present(Some(&self.window));
    }
}

fn add_editor_action<F>(
    window: &adw::ApplicationWindow,
    name: &str,
    editor: &Rc<Editor>,
    handler: F,
) where
    F: Fn(&Rc<Editor>) + 'static,
{
    let weak = Rc::downgrade(editor);
    let action = gio::SimpleAction::new(name, None);
    action.connect_activate(move |_, _| {
        if let Some(editor) = weak.upgrade() {
            handler(&editor);
        }
    });
    window.add_action(&action);
}

fn desktop_entry_available(desktop_id: &str) -> bool {
    gtk::glib::user_data_dir()
        .join("applications")
        .join(desktop_id)
        .exists()
        || std::path::Path::new("/usr/share/applications")
            .join(desktop_id)
            .exists()
}

fn auriga_desktop_id() -> Option<String> {
    for desktop_id in ["org.siriusos.Auriga.desktop", "auriga.desktop"] {
        if desktop_entry_available(desktop_id) {
            return Some(desktop_id.to_string());
        }
    }
    None
}

fn current_default_for_mime(mime: &str) -> Option<String> {
    let output = std::process::Command::new("gio")
        .args(["mime", mime])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let first_line = text.lines().next()?;
    let desktop_id = first_line.split('"').nth(1)?;
    Some(desktop_id.to_string())
}

fn image_viewer_display_name(desktop_id: &str) -> String {
    match desktop_id {
        "org.gnome.Loupe.desktop" | "org.gnome.eog.desktop" | "org.gnome.gThumb.desktop" => {
            "Image Viewer".to_string()
        }
        "auriga.desktop" | "org.siriusos.Auriga.desktop" => "Auriga".to_string(),
        _ => desktop_id.to_string(),
    }
}

fn image_viewer_default_subtitle() -> String {
    match current_default_for_mime("image/jpeg") {
        Some(desktop_id) => format!("Currently: {}", image_viewer_display_name(&desktop_id)),
        None => "No default image viewer detected".to_string(),
    }
}

fn set_mime_default(mime: &str, desktop_id: &str) -> Result<(), String> {
    if let Ok(output) = std::process::Command::new("gio")
        .args(["mime", mime, desktop_id])
        .output()
    {
        if output.status.success() {
            return Ok(());
        }
    }
    match std::process::Command::new("xdg-mime")
        .args(["default", desktop_id, mime])
        .output()
    {
        Ok(output) if output.status.success() => Ok(()),
        Ok(output) => {
            let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
            Err(if message.is_empty() {
                format!("could not set {mime}")
            } else {
                message
            })
        }
        Err(error) => Err(format!("could not run xdg-mime: {error}")),
    }
}

fn set_auriga_as_default_image_viewer() -> Result<String, String> {
    let desktop_id = auriga_desktop_id().ok_or_else(|| {
        "No installed Auriga desktop entry found; integrate Auriga with Gearlever first".to_string()
    })?;
    let mut failures = 0;
    for mime in IMAGE_MIME_TYPES {
        if set_mime_default(mime, &desktop_id).is_err() {
            failures += 1;
        }
    }
    if failures == 0 {
        Ok(desktop_id)
    } else {
        Err(format!(
            "could not set {failures} of {} image associations",
            IMAGE_MIME_TYPES.len()
        ))
    }
}

fn section_heading(text: &str) -> gtk::Label {
    let heading = gtk::Label::new(Some(text));
    heading.set_xalign(0.0);
    heading.add_css_class("heading");
    heading.set_margin_top(4);
    heading
}

fn apply_theme(theme: &str) {
    let scheme = match theme {
        "light" => adw::ColorScheme::ForceLight,
        "dark" => adw::ColorScheme::ForceDark,
        _ => adw::ColorScheme::Default,
    };
    adw::StyleManager::default().set_color_scheme(scheme);
}

fn load_custom_theme(path: Option<&Path>) -> Option<gtk::CssProvider> {
    let path = path?;
    if !path.is_file() {
        return None;
    }
    let display = gtk::gdk::Display::default()?;
    let provider = gtk::CssProvider::new();
    provider.load_from_path(path);
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 100,
    );
    Some(provider)
}

fn dimension_spin() -> gtk::SpinButton {
    let spin = gtk::SpinButton::with_range(1.0, 100000.0, 1.0);
    spin.set_digits(0);
    spin.set_numeric(true);
    spin.set_hexpand(true);
    spin.set_width_chars(7);
    spin.set_value(1920.0);
    spin
}

fn coordinate_spin() -> gtk::SpinButton {
    let spin = gtk::SpinButton::with_range(0.0, 100000.0, 1.0);
    spin.set_digits(0);
    spin.set_numeric(true);
    spin.set_hexpand(true);
    spin.set_width_chars(7);
    spin.set_value(0.0);
    spin
}

fn texture_from_image(image: &DynamicImage) -> Option<gtk::gdk::MemoryTexture> {
    let rgba = image.to_rgba8();
    let (width, height) = (rgba.width(), rgba.height());
    let stride = width as usize * 4;
    let bytes = gtk::glib::Bytes::from_owned(rgba.into_raw());
    Some(gtk::gdk::MemoryTexture::new(
        width as i32,
        height as i32,
        gtk::gdk::MemoryFormat::R8g8b8a8,
        &bytes,
        stride,
    ))
}

fn collect_images(directory: &Path, output: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_images(&path, output);
        } else if is_image_path(&path) {
            output.push(path);
        }
    }
}

fn is_image_path(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some(
            "jpg"
                | "jpeg"
                | "png"
                | "webp"
                | "tif"
                | "tiff"
                | "bmp"
                | "gif"
                | "tga"
                | "heic"
                | "heif"
                | "hif"
                | "avif"
                | "avis"
        )
    )
}

fn metadata_text(info: &ImageInfo) -> String {
    let mut text = format!(
        "Format: {}\nDimensions: {} × {}\nColor: {}\nBits per pixel: {}\nFile size: {}\n",
        info.format,
        info.width,
        info.height,
        info.color,
        info.bits_per_pixel,
        format_size(info.file_size)
    );
    if let Some(profile) = &info.color_profile {
        text.push_str(&format!("Color profile: {profile}\n"));
    }
    if !info.exif.is_empty() {
        text.push_str("\nEXIF\n");
        for (label, value) in &info.exif {
            text.push_str(&format!("{label}: {value}\n"));
        }
    }
    text
}

fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.1} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

#[cfg(test)]
mod theme_overlay_tests {
    use super::{bundled_theme, find_theme_directory_overlay_in};
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "auriga-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn bundled_overlays_cover_supported_themes() {
        for theme in [
            "Sweet",
            "Sweet-Ambar",
            "Sweet-Ambar-Blue",
            "Sweet-Ambar-Blue-Dark",
            "Sweet-Dark",
            "Sweet-mars",
            "Space-dark",
        ] {
            assert!(bundled_theme(theme, true).is_some(), "{theme} dark");
        }
        assert!(bundled_theme("Sweet", false).is_some());
        assert!(bundled_theme("Space-dark", false).is_some());
        assert!(bundled_theme("Not-A-Theme", true).is_none());
    }

    #[test]
    fn theme_directory_overlay_prefers_requested_mode() {
        let root = temp_dir("overlays");
        let overlay_dir = root.join("themes/Sweet-Test/libadwaita");
        std::fs::create_dir_all(&overlay_dir).unwrap();
        let dark = overlay_dir.join("dark.css");
        let light = overlay_dir.join("light.css");
        std::fs::write(&dark, "/* dark */").unwrap();
        std::fs::write(&light, "/* light */").unwrap();
        let theme_dirs = vec![root.join("themes")];

        assert_eq!(
            find_theme_directory_overlay_in(&theme_dirs, "Sweet-Test", true),
            Some(dark.clone())
        );
        assert_eq!(
            find_theme_directory_overlay_in(&theme_dirs, "Sweet-Test", false),
            Some(light)
        );
        std::fs::remove_file(overlay_dir.join("light.css")).unwrap();
        assert_eq!(
            find_theme_directory_overlay_in(&theme_dirs, "Sweet-Test", false),
            Some(dark)
        );
        assert!(find_theme_directory_overlay_in(&theme_dirs, "../Sweet-Test", false).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
}
