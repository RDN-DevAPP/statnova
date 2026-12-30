//! StatNova Desktop (Tauri v2) backend entry point.

#![deny(clippy::all)]

pub mod commands;
pub mod events;
pub mod history;
pub mod logging;
pub mod state;
pub mod windows;

use tauri::Manager;

use crate::commands::window::{trigger_clean_app_exit, unsaved_items_for_window, CloseGuardState};
use crate::events::{
    emit_close_confirm_requested, emit_dataset_changed, emit_windows_changed, CloseConfirmPayload,
};
use crate::state::AppState;

/// Configures and launches the Tauri v2 desktop application.
pub fn run() {
    let mut builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_process::init());

    #[cfg(desktop)]
    {
        builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    }

    let app = builder
        .manage(AppState::new())
        .manage(commands::window::StartupArgsState::from_env())
        .manage(CloseGuardState::default())
        .setup(|app| {
            let log_state = logging::init_logging(app);
            app.manage(log_state);
            let handle = app.handle().clone();
            let state = app.state::<AppState>();
            let _ = emit_dataset_changed(&handle, &state);
            let _ = emit_windows_changed(&handle);
            Ok(())
        })
        .on_window_event(|window, event| {
            let app_handle = window.app_handle();
            let guard = app_handle.state::<CloseGuardState>();
            match event {
                tauri::WindowEvent::CloseRequested { api, .. } => {
                    let label = window.label();
                    let is_main =
                        !label.starts_with("output-viewer") && !label.starts_with("syntax-editor");

                    // Bypass immediately if already exiting, explicitly confirmed, or user
                    // clicked X a second time while a confirmation prompt was pending.
                    if guard.is_exiting()
                        || guard.take_force_closing(label)
                        || guard.take_awaiting_confirm(label)
                    {
                        if is_main && !guard.is_exiting() {
                            guard.set_exiting(true);
                            let app_for_exit = app_handle.clone();
                            let current_label = label.to_string();
                            tauri::async_runtime::spawn(async move {
                                for (other_label, other_win) in app_for_exit.webview_windows() {
                                    if other_label != current_label {
                                        let _ = other_win.destroy();
                                    }
                                }
                                app_for_exit.exit(0);
                            });
                        }
                        return;
                    }

                    let state = app_handle.state::<AppState>();
                    let (scope, items, full_exit) = unsaved_items_for_window(&state, label);
                    if items.is_empty() || !guard.is_frontend_ready(label) {
                        if full_exit {
                            guard.set_exiting(true);
                            let app_for_cleanup = app_handle.clone();
                            let current_label = label.to_string();
                            tauri::async_runtime::spawn(async move {
                                for (other_label, other_win) in app_for_cleanup.webview_windows() {
                                    if other_label != current_label {
                                        let _ = other_win.destroy();
                                    }
                                }
                                app_for_cleanup.exit(0);
                            });
                        }
                        // Allow native OS close immediately without preventing close!
                        return;
                    }

                    // There are unsaved changes and the frontend confirmation modal is mounted.
                    // Never invoke webview.eval()/emit() synchronously inside WM_CLOSE on Windows.
                    guard.mark_awaiting_confirm(label);
                    api.prevent_close();
                    let label_owned = label.to_string();
                    let payload = CloseConfirmPayload {
                        target_label: label_owned.clone(),
                        scope,
                        items,
                        full_exit,
                    };
                    let app_for_emit = app_handle.clone();
                    tauri::async_runtime::spawn(async move {
                        if emit_close_confirm_requested(&app_for_emit, &label_owned, payload)
                            .is_err()
                        {
                            if full_exit {
                                trigger_clean_app_exit(app_for_emit);
                            } else if let Some(w) = app_for_emit.get_webview_window(&label_owned) {
                                let g = app_for_emit.state::<CloseGuardState>();
                                g.mark_force_closing(&label_owned);
                                let _ = w.destroy();
                            }
                        }
                    });
                }
                tauri::WindowEvent::Destroyed => {
                    let label = window.label().to_string();
                    guard.clear_window(&label);
                    if label == "data-editor" && !guard.is_exiting() {
                        trigger_clean_app_exit(app_handle.clone());
                    } else if !guard.is_exiting() {
                        let app_for_emit = app_handle.clone();
                        tauri::async_runtime::spawn(async move {
                            let _ = emit_windows_changed(&app_for_emit);
                        });
                    }
                }
                tauri::WindowEvent::Focused(_) => {
                    // Only broadcast window-focus changes when multiple windows are open,
                    // and always emit off the main thread to avoid WebView2 re-entrancy.
                    if !guard.is_exiting() && app_handle.webview_windows().len() > 1 {
                        let app_for_emit = app_handle.clone();
                        tauri::async_runtime::spawn(async move {
                            let _ = emit_windows_changed(&app_for_emit);
                        });
                    }
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::dataset::get_session_snapshot,
            commands::dataset::new_dataset,
            commands::dataset::set_active_dataset,
            commands::dataset::close_dataset,
            commands::dataset::get_dataset_preview_page,
            commands::dataset::get_variable_metadata_list,
            commands::editor::get_variable_definitions,
            commands::editor::get_data_page,
            commands::editor::set_cell_value,
            commands::editor::set_cell_by_col_index,
            commands::editor::bulk_paste_cells,
            commands::editor::clear_selected_cells,
            commands::editor::insert_cases,
            commands::editor::delete_cases,
            commands::editor::insert_variable,
            commands::editor::delete_variable,
            commands::editor::rename_variable,
            commands::editor::update_variable_metadata,
            commands::editor::change_variable_type,
            commands::editor::reorder_variables,
            commands::editor::find_in_dataset,
            commands::editor::replace_in_dataset,
            commands::editor::undo_edit,
            commands::editor::redo_edit,
            commands::editor::load_sample_dataset,
            commands::transform::transform_validate_expression,
            commands::transform::transform_compute_variable,
            commands::transform::transform_count_values,
            commands::transform::transform_shift_values,
            commands::transform::transform_replace_missing,
            commands::transform::transform_recode_same,
            commands::transform::transform_recode_different,
            commands::transform::transform_auto_recode,
            commands::transform::transform_dummy_variables,
            commands::transform::transform_visual_binning,
            commands::transform::transform_optimal_binning,
            commands::transform::transform_rank_cases,
            commands::data_ops::data_sort_cases,
            commands::data_ops::data_sort_variables,
            commands::data_ops::data_transpose,
            commands::data_ops::data_merge_add_cases,
            commands::data_ops::data_merge_add_variables,
            commands::data_ops::data_restructure_wide_to_long,
            commands::data_ops::data_restructure_long_to_wide,
            commands::data_ops::data_aggregate,
            commands::data_ops::data_split_file,
            commands::data_ops::data_select_cases,
            commands::data_ops::data_weight_cases,
            commands::data_ops::data_identify_duplicates,
            commands::data_ops::data_identify_unusual,
            commands::data_ops::data_validate,
            commands::data_ops::data_automated_prep,
            commands::io::inspect_file,
            commands::io::list_excel_sheets,
            commands::io::open_dataset_file,
            commands::io::save_dataset_file,
            commands::io::list_sqlite_tables,
            commands::io::import_sqlite_query,
            commands::window::open_window,
            commands::window::focus_window,
            commands::window::list_windows,
            commands::window::exit_app,
            commands::window::get_unsaved_summary,
            commands::window::register_close_guard,
            commands::window::unregister_close_guard,
            commands::window::cancel_close_window,
            commands::window::confirm_close_window,
            commands::window::consume_startup_files,
            logging::get_log_info,
            logging::open_log_directory,
            commands::prefs::get_ui_prefs,
            commands::prefs::update_ui_prefs,
            commands::prefs::toggle_value_labels,
            commands::prefs::get_recent_files,
            commands::syntax::get_syntax_state,
            commands::syntax::update_syntax_content,
            commands::syntax::new_syntax_document,
            commands::syntax::open_syntax_file,
            commands::syntax::save_syntax_file,
            commands::syntax::validate_syntax,
            commands::syntax::extract_current_command,
            commands::syntax::paste_syntax_to_editor,
            commands::syntax::generate_and_paste_syntax,
            commands::syntax::run_syntax,
            commands::syntax::get_output_log,
            commands::syntax::clear_output_log,
            commands::syntax::detect_script_runtimes_cmd,
            commands::syntax::get_script_bridge_config,
            commands::syntax::update_script_bridge_config,
            commands::syntax::load_production_job_file,
            commands::syntax::save_production_job_file,
            commands::syntax::run_production_job_ui,
            commands::output::get_output_document,
            commands::output::new_output_document,
            commands::charts::update_chart_spec,
            commands::charts::build_chart_from_dataset,
            commands::extensions::list_custom_dialogs,
            commands::extensions::save_custom_dialog,
            commands::extensions::delete_custom_dialog,
            commands::extensions::toggle_custom_dialog,
            commands::extensions::import_custom_dialog_file,
            commands::extensions::export_custom_dialog_file,
            commands::extensions::run_custom_dialog,
            commands::extensions::get_engine_health,
            commands::output::set_active_output_document,
            commands::output::open_output_file,
            commands::output::save_output_file,
            commands::output::load_sample_output_document,
            commands::output::delete_output_nodes,
            commands::output::set_output_node_visibility,
            commands::output::rename_output_node,
            commands::output::move_output_node,
            commands::output::undo_output_edit,
            commands::output::redo_output_edit,
            commands::output::render_pivot_table,
            commands::output::apply_pivot_action,
            commands::output::get_pivot_clipboard_payload,
            commands::output::add_workbook_cell,
            commands::output::update_workbook_cell,
            commands::output::run_workbook_syntax_cell,
            commands::output::export_output_document,
            commands::output::oms_list_rules,
            commands::output::oms_upsert_rule,
            commands::output::oms_delete_rule,
            commands::output::oms_flush_all,
            commands::analyze::list_registered_procedures,
            commands::analyze::run_statistical_procedure,
            commands::analyze::paste_procedure_syntax,
            commands::analyze::list_multiple_response_sets,
            commands::analyze::define_multiple_response_set,
            commands::analyze::delete_multiple_response_set,
        ])
        .build(tauri::generate_context!());

    match app {
        Ok(application) => application.run(|_app_handle, _event| {
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Opened { urls } = _event {
                let app_clone = _app_handle.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    let state = app_clone.state::<AppState>();
                    let mut report = commands::window::StartupConsumeReport::default();
                    for url in urls {
                        if let Ok(path) = url.to_file_path() {
                            if path.is_file() {
                                commands::window::open_startup_path(
                                    &app_clone,
                                    &state,
                                    &path,
                                    &mut report,
                                );
                            }
                        }
                    }
                });
            }
        }),
        Err(err) => {
            tracing::error!(error = %err, "failed to start StatNova Desktop");
        }
    }
}
