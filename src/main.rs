mod image_ops;
mod state;

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::gio;
use gtk4::prelude::*;
use image::DynamicImage;
use libadwaita as adw;
use libadwaita::prelude::*;

use crate::image_ops::{ExportOptions, FillMode, Filter, ImageInfo, LoadedImage, OutputFormat};
use crate::state::State;

thread_local! {
    static CURRENT_EDITOR: RefCell<Option<Rc<Editor>>> = const { RefCell::new(None) };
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
    editor
}

#[derive(Clone, Copy, Debug, Default)]
struct Transform {
    rotate_90: u8,
    flip_h: bool,
    flip_v: bool,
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
    output_label: gtk::Label,
    export_button: gtk::Button,
    status: gtk::Label,
    panels_hidden: Cell<bool>,
    files: RefCell<Vec<PathBuf>>,
    output_dir: RefCell<Option<PathBuf>>,
    state: RefCell<State>,
    current: RefCell<Option<Rc<DynamicImage>>>,
    transform: RefCell<Transform>,
    updating_dimensions: Cell<bool>,
}

impl Editor {
    fn new(application: &adw::Application) -> Rc<Self> {
        let state = State::load();
        let initial_output = state.last_export_dir.clone();
        let window = adw::ApplicationWindow::builder()
            .application(application)
            .title("Auriga")
            .default_width(1280)
            .default_height(820)
            .build();

        let header = adw::HeaderBar::new();
        let title = gtk::Label::new(Some("Auriga"));
        title.add_css_class("title");
        header.set_title_widget(Some(&title));

        let open_button = gtk::Button::with_label("Open");
        open_button.set_tooltip_text(Some("Open images"));
        let open_folder_button = gtk::Button::with_label("Open folder");
        open_folder_button.set_tooltip_text(Some("Open every image in a folder"));
        let export_button = gtk::Button::with_label("Export all");
        export_button.add_css_class("suggested-action");
        export_button.set_sensitive(false);
        let hide_panels_button = gtk::Button::with_label("Hide panels");
        hide_panels_button.set_tooltip_text(Some("Hide all panels (F10 or H)"));
        let fullscreen_button = gtk::Button::with_label("Fullscreen");
        fullscreen_button.set_tooltip_text(Some(
            "Toggle fullscreen (F11). Press F10 or H to hide or show panels.",
        ));
        header.pack_start(&open_button);
        header.pack_start(&open_folder_button);
        header.pack_end(&export_button);
        header.pack_end(&hide_panels_button);
        header.pack_end(&fullscreen_button);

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
        picture.set_hexpand(true);
        picture.set_vexpand(true);
        let preview = gtk::Box::new(gtk::Orientation::Vertical, 0);
        preview.set_hexpand(true);
        preview.set_vexpand(true);
        preview.append(&picture);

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

        let format_labels: Vec<&str> = OutputFormat::ALL
            .iter()
            .map(|format| format.label())
            .collect();
        let format_dropdown = gtk::DropDown::from_strings(&format_labels);
        let quality_spin = gtk::SpinButton::with_range(1.0, 100.0, 1.0);
        quality_spin.set_digits(0);
        quality_spin.set_numeric(true);
        quality_spin.set_value(90.0);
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
        export_grid.attach(&gtk::Label::new(Some("Output folder")), 0, 2, 1, 1);
        export_grid.attach(&output_row, 1, 2, 1, 1);
        export_grid.attach(&export_panel_button, 0, 3, 2, 1);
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
        controls.append(&section_heading("Export"));
        controls.append(&export_grid);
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
        panes.append(&preview);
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

        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&panes);
        content.append(&status);

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&content));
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
            output_label,
            export_button: export_panel_button.clone(),
            status,
            panels_hidden: Cell::new(false),
            files: RefCell::new(Vec::new()),
            output_dir: RefCell::new(initial_output),
            state: RefCell::new(state),
            current: RefCell::new(None),
            transform: RefCell::new(Transform::default()),
            updating_dimensions: Cell::new(false),
        });

        let weak = Rc::downgrade(&editor);
        open_button.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.open_files_dialog();
            }
        });
        let weak = Rc::downgrade(&editor);
        open_folder_button.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.open_folder_dialog();
            }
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
        let weak = Rc::downgrade(&editor);
        editor.window.connect_fullscreened_notify(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.show_panels(true);
            }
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
        let shortcuts = gtk::EventControllerKey::new();
        shortcuts.set_propagation_phase(gtk::PropagationPhase::Capture);
        shortcuts.connect_key_pressed(move |_, key, _, _| {
            let Some(editor) = weak.upgrade() else {
                return gtk::glib::Propagation::Proceed;
            };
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
                _ => gtk::glib::Propagation::Proceed,
            }
        });
        editor.window.add_controller(shortcuts);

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
                editor.update_preview();
            }
        });
        let weak = Rc::downgrade(&editor);
        flip_v.connect_clicked(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.transform.borrow_mut().flip_v ^= true;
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

        editor.update_resize_controls();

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
                self.metadata_label.set_text("No image selected");
                self.status.set_text(&error);
                self.show_error("Could not load image", &error);
            }
        }
    }

    fn apply_loaded_image(&self, loaded: LoadedImage) {
        let LoadedImage { image, info } = loaded;
        self.metadata_label.set_text(&metadata_text(&info));
        self.current.replace(Some(Rc::new(image)));
        self.transform.replace(Transform::default());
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
        self.update_preview();
    }

    fn reset_transform(&self) {
        self.transform.replace(Transform::default());
        if let Some((width, height)) = self.source_dimensions() {
            self.set_dimensions(width, height);
        }
        self.update_preview();
    }

    fn update_preview(&self) {
        let Some(current) = self.current.borrow().clone() else {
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
        let preview = image.thumbnail(1400, 1000);
        let mut bytes = Vec::new();
        if preview
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .is_err()
        {
            return;
        }
        if let Ok(texture) = gtk::gdk::Texture::from_bytes(&gtk::glib::Bytes::from_owned(bytes)) {
            self.picture.set_paintable(Some(&texture));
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
        let status = self.status.clone();
        export_button.set_sensitive(false);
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
                    status.set_text(&format!("Exported {}", status_target.display()));
                    gtk::glib::ControlFlow::Break
                }
                Ok(Err(error)) => {
                    export_button.set_sensitive(true);
                    status.set_text(&format!("Export failed: {error}"));
                    gtk::glib::ControlFlow::Break
                }
                Err(mpsc::TryRecvError::Empty) => gtk::glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => {
                    export_button.set_sensitive(true);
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
        let (sender, receiver) = mpsc::channel::<(usize, Vec<String>)>();
        let export_button = self.export_button.clone();
        let status = self.status.clone();
        let thread_dir = output_dir.clone();
        export_button.set_sensitive(false);
        status.set_text(&format!(
            "Exporting {} image{}…",
            files.len(),
            if files.len() == 1 { "" } else { "s" }
        ));

        std::thread::spawn(move || {
            let mut exported = 0usize;
            let mut errors = Vec::new();
            for source in files {
                let target = image_ops::output_path(&source, &thread_dir, options.format);
                match image_ops::export_image(&source, &target, &options) {
                    Ok(()) => exported += 1,
                    Err(error) => errors.push(format!("{}: {error}", source.display())),
                }
            }
            let _ = sender.send((exported, errors));
        });

        let status_dir = output_dir.clone();
        gtk::glib::timeout_add_local(Duration::from_millis(100), move || {
            match receiver.try_recv() {
                Ok((exported, errors)) => {
                    export_button.set_sensitive(true);
                    if errors.is_empty() {
                        status.set_text(&format!(
                            "Exported {exported} image{} to {}",
                            if exported == 1 { "" } else { "s" },
                            status_dir.display()
                        ));
                    } else {
                        status.set_text(&format!(
                            "Exported {exported}; {} failed. {}",
                            errors.len(),
                            errors[0]
                        ));
                        for error in errors.iter().skip(1) {
                            eprintln!("{error}");
                        }
                    }
                    gtk::glib::ControlFlow::Break
                }
                Err(mpsc::TryRecvError::Empty) => gtk::glib::ControlFlow::Continue,
                Err(mpsc::TryRecvError::Disconnected) => {
                    export_button.set_sensitive(true);
                    status.set_text("Export failed");
                    gtk::glib::ControlFlow::Break
                }
            }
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

fn section_heading(text: &str) -> gtk::Label {
    let heading = gtk::Label::new(Some(text));
    heading.set_xalign(0.0);
    heading.add_css_class("heading");
    heading.set_margin_top(4);
    heading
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
