#include <gtk/gtk.h>
#include <gmodule.h>
#include <gdk/gdkwayland.h>
#include <glib/gstdio.h>
#include <json-c/json.h>
#include <string.h>
#include <unistd.h>
#include <wayland-client.h>

static gboolean publish_workspaces(gpointer data)
{
    GtkWidget *box = GTK_WIDGET(data);
    g_object_set_data(G_OBJECT(box), "dmon-publish-workspaces", NULL);
    if (!gtk_widget_get_mapped(box))
        return G_SOURCE_REMOVE;

    GtkWidget *bar = gtk_widget_get_toplevel(box);
    GdkWindow *window = gtk_widget_get_window(bar);
    if (!window || !GDK_IS_WAYLAND_WINDOW(window))
        return G_SOURCE_REMOVE;
    struct wl_surface *surface = gdk_wayland_window_get_wl_surface(window);
    if (!surface)
        return G_SOURCE_REMOVE;

    const gchar *prefix = "sway-workspace-";
    struct json_object *targets = json_object_new_array();
    GList *children = gtk_container_get_children(GTK_CONTAINER(box));
    for (GList *entry = children; entry; entry = entry->next) {
        GtkWidget *button = GTK_WIDGET(entry->data);
        const gchar *name = gtk_widget_get_name(button);
        gint x, y;
        if (!GTK_IS_BUTTON(button) || !g_str_has_prefix(name, prefix) ||
            !gtk_widget_get_mapped(button) ||
            !gtk_widget_translate_coordinates(button, bar, 0, 0, &x, &y))
            continue;
        struct json_object *target = json_object_new_object();
        json_object_object_add(target, "workspace", json_object_new_string(name + strlen(prefix)));
        json_object_object_add(target, "x", json_object_new_int(x));
        json_object_object_add(target, "y", json_object_new_int(y));
        json_object_object_add(target, "width", json_object_new_int(gtk_widget_get_allocated_width(button)));
        json_object_object_add(target, "height", json_object_new_int(gtk_widget_get_allocated_height(button)));
        json_object_array_add(targets, target);
    }
    g_list_free(children);
    g_autofree gchar *name = g_strdup_printf("dmon-workspaces-%ld-%u.json",
        (long)getpid(), wl_proxy_get_id((struct wl_proxy *)surface));
    g_autofree gchar *path = g_build_filename(g_get_user_runtime_dir(), name, NULL);
    if (g_file_set_contents(path, json_object_to_json_string_ext(targets, JSON_C_TO_STRING_PLAIN), -1, NULL))
        g_object_set_data_full(G_OBJECT(box), "dmon-workspace-map", g_strdup(path), g_free);
    json_object_put(targets);
    return G_SOURCE_REMOVE;
}

static void workspace_box_allocated(GtkWidget *box, GtkAllocation *allocation, gpointer data)
{
    if (!g_object_get_data(G_OBJECT(box), "dmon-publish-workspaces")) {
        g_object_set_data(G_OBJECT(box), "dmon-publish-workspaces", GINT_TO_POINTER(1));
        g_idle_add_full(G_PRIORITY_DEFAULT_IDLE, publish_workspaces, g_object_ref(box), g_object_unref);
    }
}

static void workspace_box_unmapped(GtkWidget *box, gpointer data)
{
    const gchar *path = g_object_get_data(G_OBJECT(box), "dmon-workspace-map");
    if (path)
        g_unlink(path);
}

static void workspace_button_unmapped(GtkWidget *button, gpointer data)
{
    GtkWidget *box = gtk_widget_get_parent(button);
    if (box && g_strcmp0(gtk_widget_get_name(box), "workspaces") == 0)
        workspace_box_allocated(box, NULL, NULL);
}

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
    if (GTK_IS_BOX(button) && g_strcmp0(gtk_widget_get_name(button), "workspaces") == 0) {
        if (!g_object_get_data(G_OBJECT(button), "dmon-workspace-hook")) {
            g_object_set_data(G_OBJECT(button), "dmon-workspace-hook", GINT_TO_POINTER(1));
            g_signal_connect(button, "size-allocate", G_CALLBACK(workspace_box_allocated), NULL);
            g_signal_connect(button, "unmap", G_CALLBACK(workspace_box_unmapped), NULL);
        }
        workspace_box_allocated(button, NULL, NULL);
        return TRUE;
    }
    if (!GTK_IS_BUTTON(button) || g_object_get_data(G_OBJECT(button), "dmon-file-drop"))
        return TRUE;
    GtkWidget *box = gtk_widget_get_parent(button);
    if (box && g_strcmp0(gtk_widget_get_name(box), "workspaces") == 0) {
        if (!g_object_get_data(G_OBJECT(button), "dmon-workspace-hook")) {
            g_object_set_data(G_OBJECT(button), "dmon-workspace-hook", GINT_TO_POINTER(1));
            g_signal_connect(button, "unmap", G_CALLBACK(workspace_button_unmapped), NULL);
        }
        workspace_box_allocated(box, NULL, NULL);
        return TRUE;
    }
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
