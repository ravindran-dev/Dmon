#include <gtk/gtk.h>
#include <gmodule.h>

G_MODULE_EXPORT void gtk_module_init(gint *argc, gchar ***argv)
{
    (void)argc;
    (void)argv;
}

G_MODULE_EXPORT void gtk_module_display_init(GdkDisplay *display)
{
    GdkScreen *screen = gdk_display_get_default_screen(display);
    GtkSettings *settings = gtk_settings_get_for_screen(screen);
    g_object_set(settings, "gtk-icon-theme-name", "DmonFiles", NULL);
}
