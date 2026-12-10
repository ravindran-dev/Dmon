#!/usr/bin/env python3
"""Bake the Dmon Lofi greeter's edge gradients into the lock wallpaper."""

import sys

import cairo


def render(source, destination):
    width, height = 1920, 1080
    wallpaper = cairo.ImageSurface.create_from_png(source)
    backdrop = cairo.ImageSurface(cairo.FORMAT_RGB24, width, height)
    cr = cairo.Context(backdrop)
    cr.set_source_rgb(11 / 255, 10 / 255, 15 / 255)
    cr.paint()

    image_width, image_height = wallpaper.get_width(), wallpaper.get_height()
    scale = max(width / image_width, height / image_height)
    cr.save()
    cr.translate((width - image_width * scale) / 2, (height - image_height * scale) / 2)
    cr.scale(scale, scale)
    cr.set_source_surface(wallpaper)
    cr.paint()
    cr.restore()

    rgb = (7 / 255, 6 / 255, 10 / 255)
    left = cairo.LinearGradient(0, 0, width, 0)
    left.add_color_stop_rgba(0, *rgb, 0x8C / 255)
    left.add_color_stop_rgba(0.45, *rgb, 0x1A / 255)
    left.add_color_stop_rgba(1, *rgb, 0)
    cr.set_source(left)
    cr.paint()

    bottom = cairo.LinearGradient(0, 0, 0, height)
    bottom.add_color_stop_rgba(0.6, *rgb, 0)
    bottom.add_color_stop_rgba(1, *rgb, 0x8C / 255)
    cr.set_source(bottom)
    cr.paint()
    backdrop.write_to_png(destination)


if __name__ == "__main__":
    render(*sys.argv[1:])
