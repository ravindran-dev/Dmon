#include <gtk/gtk.h>
#include <gmodule.h>

static void open_format_wheel(GtkWidget *button, GdkDragContext *drag,
                              gint x, gint y, GtkSelectionData *data,
                              guint info, guint time, gpointer user_data)
{
    g_auto(GStrv) uris = gtk_selection_data_get_uris(data);
    g_autoptr(GPtrArray) args = g_ptr_array_new_with_free_func(g_free);
    g_ptr_array_add(args, g_build_filename(g_get_user_config_dir(), "sway", "dmon-run.sh", NULL));
    g_ptr_array_add(args, g_strdup("format-wheel"));
    for (gchar **uri = uris; uri && *uri; uri++) {
        g_autoptr(GFile) file = g_file_new_for_uri(*uri);
        gchar *path = g_file_get_path(file);
        if (path)
            g_ptr_array_add(args, path);
    }

    gboolean accepted = FALSE;
    if (args->len > 2) {
        g_autoptr(GError) error = NULL;
        g_ptr_array_add(args, NULL);
        accepted = g_spawn_async(NULL, (gchar **)args->pdata, NULL, 0,
                                 NULL, NULL, NULL, &error);
        if (!accepted)
            g_warning("Could not open Dmon Format Wheel: %s", error->message);
    }
    gtk_drag_finish(drag, accepted, FALSE, time);
}

static gboolean attach_drop_target(GSignalInvocationHint *hint,
                                   guint n_values, const GValue *values, gpointer data)
{
    GtkWidget *button = g_value_get_object(values);
    if (!GTK_IS_BUTTON(button) || g_object_get_data(G_OBJECT(button), "dmon-file-drop"))
        return TRUE;
    for (GtkWidget *parent = gtk_widget_get_parent(button); parent;
         parent = gtk_widget_get_parent(parent)) {
        GtkStyleContext *style = gtk_widget_get_style_context(parent);
        if (g_strcmp0(gtk_widget_get_name(parent), "image") != 0 ||
            !gtk_style_context_has_class(style, "dmon"))
            continue;
        const GtkTargetEntry target = { (gchar *)"text/uri-list", 0, 0 };
        gtk_drag_dest_set(button, GTK_DEST_DEFAULT_ALL, &target, 1, GDK_ACTION_COPY);
        g_signal_connect(button, "drag-data-received", G_CALLBACK(open_format_wheel), NULL);
        g_object_set_data(G_OBJECT(button), "dmon-file-drop", GINT_TO_POINTER(1));
        break;
    }
    return TRUE;
}

G_MODULE_EXPORT void gtk_module_init(gint *argc, gchar ***argv)
{
    gpointer widget_class = g_type_class_ref(GTK_TYPE_WIDGET);
    guint map = g_signal_lookup("map", GTK_TYPE_WIDGET);
    g_signal_add_emission_hook(map, 0, attach_drop_target, NULL, NULL);
    g_type_class_unref(widget_class);
}
