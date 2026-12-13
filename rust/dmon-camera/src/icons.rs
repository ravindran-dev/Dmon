//! Dmon's line icons, drawn on a 24 px grid.
use gtk::cairo::{Context, LineCap, LineJoin};
use std::f64::consts::PI;

type P = (f64, f64);

fn poly(cr: &Context, points: &[P], close: bool) {
    cr.new_sub_path();
    for (i, &(x, y)) in points.iter().enumerate() {
        if i == 0 { cr.move_to(x, y) } else { cr.line_to(x, y) }
    }
    if close {
        cr.close_path();
    }
}

fn line(cr: &Context, x1: f64, y1: f64, x2: f64, y2: f64) {
    poly(cr, &[(x1, y1), (x2, y2)], false);
}

fn rect(cr: &Context, x: f64, y: f64, w: f64, h: f64) {
    crate::widgets::rounded(cr, x, y, w, h, 1.8);
}

fn circle(cr: &Context, x: f64, y: f64, r: f64) {
    cr.new_sub_path();
    cr.arc(x, y, r, 0.0, 2.0 * PI);
}

/// An arc in Qt's convention: degrees counter-clockwise from three o'clock.
fn arc(cr: &Context, x: f64, y: f64, r: f64, start: f64, span: f64) {
    cr.new_sub_path();
    cr.arc_negative(x, y, r, -start * PI / 180.0, -(start + span) * PI / 180.0);
}

/// Draw `name` into a 24 by 24 box with the context's current source.
pub fn draw(cr: &Context, name: &str) {
    cr.set_line_width(1.65);
    cr.set_line_cap(LineCap::Round);
    cr.set_line_join(LineJoin::Round);
    match name {
        "camera-photo" => {
            poly(cr, &[(3., 8.), (7.7, 8.), (9.4, 5.), (14.6, 5.), (16.3, 8.), (21., 8.)], false);
            poly(cr, &[(3., 8.), (3., 18.5), (21., 18.5), (21., 8.)], false);
            circle(cr, 12., 13.1, 3.1);
        }
        "camera-video" => {
            rect(cr, 3., 7., 12., 10.);
            poly(cr, &[(15., 10.), (21., 7.), (21., 17.), (15., 14.)], false);
        }
        "portrait" => {
            circle(cr, 12., 8., 3.);
            cr.save().ok();
            cr.translate(12., 19.5);
            cr.scale(7., 6.5);
            cr.new_sub_path();
            cr.arc(0., 0., 1., PI, 2. * PI);
            cr.restore().ok();
        }
        "scanner" => {
            rect(cr, 6., 3.5, 12., 17.);
            for y in [8., 12., 16.] {
                line(cr, 9., y, 15., y);
            }
        }
        "barcode" => {
            rect(cr, 4., 4., 6., 6.);
            rect(cr, 14., 4., 6., 6.);
            rect(cr, 4., 14., 6., 6.);
            poly(cr, &[(14., 14.), (17., 14.), (17., 20.), (20., 20.), (20., 16.)], false);
        }
        "grid" => {
            rect(cr, 4., 4., 16., 16.);
            for at in [9., 15.] {
                line(cr, 4., at, 20., at);
                line(cr, at, 4., at, 20.);
            }
        }
        "gallery" => {
            rect(cr, 4., 5., 16., 14.);
            circle(cr, 9., 10., 1.3);
            poly(cr, &[(5., 17.), (10., 13.), (13., 15.), (16.5, 11.5), (19., 14.)], false);
        }
        "settings" => {
            for y in [6., 12., 18.] {
                let x = if y == 12. { 15. } else { 8. };
                line(cr, 4., y, x - 2., y);
                line(cr, x + 2., y, 20., y);
                circle(cr, x, y, 1.8);
            }
        }
        "fullscreen" => {
            poly(cr, &[(4., 9.), (4., 4.), (9., 4.)], false);
            poly(cr, &[(15., 4.), (20., 4.), (20., 9.)], false);
            poly(cr, &[(20., 15.), (20., 20.), (15., 20.)], false);
            poly(cr, &[(9., 20.), (4., 20.), (4., 15.)], false);
        }
        "stop" => rect(cr, 6., 6., 12., 12.),
        "pause" => {
            line(cr, 9., 6., 9., 18.);
            line(cr, 15., 6., 15., 18.);
        }
        "timer" => {
            circle(cr, 12., 13., 7.);
            line(cr, 12., 13., 15., 10.);
            line(cr, 10., 3., 14., 3.);
            line(cr, 12., 3., 12., 6.);
        }
        "aspect" => {
            rect(cr, 3., 6., 18., 12.);
            line(cr, 8., 15., 11., 11.);
            line(cr, 13., 13., 16., 9.);
        }
        "folder" => poly(cr, &[(3., 18.), (3., 6.), (9., 6.), (11., 8.), (21., 8.), (21., 18.), (3., 18.)], false),
        "mirror" => {
            poly(cr, &[(9.5, 7.), (3.5, 17.), (9.5, 17.), (9.5, 7.)], false);
            poly(cr, &[(14.5, 7.), (20.5, 17.), (14.5, 17.), (14.5, 7.)], false);
            line(cr, 12., 4., 12., 20.);
        }
        "resolution" => {
            rect(cr, 3., 5., 18., 13.);
            line(cr, 8., 21., 16., 21.);
            line(cr, 12., 18., 12., 21.);
        }
        "filmstrip" => {
            rect(cr, 3., 6., 18., 12.);
            line(cr, 8., 6., 8., 18.);
            line(cr, 16., 6., 16., 18.);
        }
        "sidebar" => {
            rect(cr, 3., 5., 18., 14.);
            line(cr, 9., 5., 9., 19.);
        }
        "switch-camera" => {
            arc(cr, 12., 12., 7., 30., 150.);
            arc(cr, 12., 12., 7., 210., 150.);
            poly(cr, &[(17.5, 4.5), (18.2, 8.6), (14., 8.8)], false);
            poly(cr, &[(6.5, 19.5), (5.8, 15.4), (10., 15.2)], false);
        }
        "copy" => {
            rect(cr, 8., 8., 12., 12.);
            poly(cr, &[(5., 16.), (4., 16.), (4., 4.), (16., 4.), (16., 5.)], false);
        }
        "open" => {
            poly(cr, &[(13., 5.), (19., 5.), (19., 11.)], false);
            line(cr, 19., 5., 11., 13.);
            poly(cr, &[(10., 6.), (5., 6.), (5., 19.), (18., 19.), (18., 14.)], false);
        }
        "edit" => {
            poly(cr, &[(4., 20.), (5., 15.5), (15.5, 5.), (19., 8.5), (8.5, 19.)], true);
            line(cr, 13.5, 7., 17., 10.5);
        }
        "rename" => {
            rect(cr, 3., 8., 18., 8.);
            line(cr, 14., 5., 14., 19.);
            line(cr, 12., 5., 16., 5.);
            line(cr, 12., 19., 16., 19.);
        }
        "star" | "star-filled" => {
            poly(cr, &[(12., 3.5), (14.6, 9.), (20.5, 9.7), (16.2, 13.8), (17.3, 19.7), (12., 16.8), (6.7, 19.7), (7.8, 13.8), (3.5, 9.7), (9.4, 9.)], true);
            if name == "star-filled" {
                let _ = cr.fill_preserve();
            }
        }
        "mail" => {
            rect(cr, 3., 6., 18., 12.);
            poly(cr, &[(3.5, 7.), (12., 13.), (20.5, 7.)], false);
        }
        "trash" => {
            line(cr, 4., 7., 20., 7.);
            poly(cr, &[(9., 7.), (9., 4.), (15., 4.), (15., 7.)], false);
            poly(cr, &[(6., 7.), (7., 20.), (17., 20.), (18., 7.)], false);
            line(cr, 10., 11., 10., 16.);
            line(cr, 14., 11., 14., 16.);
        }
        "previous" => poly(cr, &[(14.5, 6.), (8.5, 12.), (14.5, 18.)], false),
        "next" => poly(cr, &[(9.5, 6.), (15.5, 12.), (9.5, 18.)], false),
        "up" => poly(cr, &[(6., 14.5), (12., 8.5), (18., 14.5)], false),
        "down" => poly(cr, &[(6., 9.5), (12., 15.5), (18., 9.5)], false),
        "rotate" => {
            arc(cr, 12., 12., 7., 90., 280.);
            poly(cr, &[(9., 2.5), (12.5, 5.), (9.5, 8.)], false);
        }
        "reset" => {
            arc(cr, 12., 12., 7., 180., 290.);
            poly(cr, &[(2.5, 9.), (5., 12.5), (8.2, 9.8)], false);
        }
        "play" => poly(cr, &[(8., 5.), (19., 12.), (8., 19.)], true),
        "check" => poly(cr, &[(5., 12.5), (10., 17.), (19., 7.)], false),
        "histogram" => {
            for (x, y) in [(5., 14.), (9., 9.), (13., 5.), (17., 11.)] {
                line(cr, x, 19., x, y);
            }
        }
        "fill" => {
            rect(cr, 4., 5., 16., 14.);
            line(cr, 8., 9., 16., 15.);
            line(cr, 16., 9., 8., 15.);
        }
        "framing" => {
            poly(cr, &[(4., 8.), (4., 4.), (8., 4.)], false);
            poly(cr, &[(16., 4.), (20., 4.), (20., 8.)], false);
            poly(cr, &[(20., 16.), (20., 20.), (16., 20.)], false);
            poly(cr, &[(8., 20.), (4., 20.), (4., 16.)], false);
            line(cr, 10., 12., 14., 12.);
            line(cr, 12., 10., 12., 14.);
        }
        "mute" => {
            poly(cr, &[(4., 9.), (8., 9.), (13., 5.), (13., 19.), (8., 15.), (4., 15.)], true);
            line(cr, 16., 9., 21., 15.);
            line(cr, 21., 9., 16., 15.);
        }
        "close" => {
            line(cr, 6., 6., 18., 18.);
            line(cr, 18., 6., 6., 18.);
        }
        _ => {}
    }
    let _ = cr.stroke();
}
