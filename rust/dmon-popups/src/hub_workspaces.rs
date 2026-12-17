use crate::{search::Item, sway};
use serde_json::Value;

pub struct Group {
    pub workspace: Item,
    pub windows: Vec<Item>,
}

pub fn from_sway(spaces: &[Value], tree: &Value) -> Vec<Group> {
    let mut groups: Vec<_> = spaces
        .iter()
        .filter_map(|space| {
            let name = space["name"].as_str()?;
            let focused = space["focused"] == true;
            let place = space["output"].as_str().unwrap_or("");
            let detail = if focused {
                format!("{place} · Current")
            } else {
                place.to_owned()
            };
            Some(Group {
                workspace: Item::new(
                    &format!("@ws:{name}"),
                    &format!("Workspace {name}"),
                    &detail,
                    "dmon-screen",
                    if focused { "lime" } else { "" },
                    "",
                ),
                windows: Vec::new(),
            })
        })
        .collect();

    sway::walk(tree, |node, _| {
        if node["type"] != "workspace" {
            return;
        }
        let Some(name) = node["name"].as_str() else {
            return;
        };
        let workspace = format!("@ws:{name}");
        let Some(group) = groups
            .iter_mut()
            .find(|group| group.workspace.id == workspace)
        else {
            return;
        };
        sway::walk(node, |window, _| {
            let app = window["app_id"]
                .as_str()
                .or_else(|| window["window_properties"]["class"].as_str());
            if app.is_none() && !window["window"].is_number() && window["shell"] != "xdg_shell" {
                return;
            }
            let Some(id) = window["id"].as_u64() else {
                return;
            };
            let app = app.unwrap_or("Window");
            let title = window["name"]
                .as_str()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or(app);
            let detail = if window["urgent"] == true {
                format!("{app} · Needs attention")
            } else {
                app.into()
            };
            group.windows.push(Item::new(
                &format!("@win:{id}"),
                title,
                &detail,
                "window-new-symbolic",
                if window["urgent"] == true {
                    "amber"
                } else {
                    ""
                },
                &group.workspace.title,
            ));
        });
        group.windows.sort_by_key(|item| item.title.to_lowercase());
    });
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tracks_wayland_and_x11_windows_by_container_and_skips_scratchpad() {
        let spaces = [json!({"name":"1","focused":true}), json!({"name":"Code"})];
        let tree = json!({"nodes":[
            {"type":"output","nodes":[
                {"type":"workspace","name":"1","nodes":[{"type":"con","nodes":[
                    {"id":17,"name":"Files","app_id":"thunar"}
                ]}]},
                {"type":"workspace","name":"Code","floating_nodes":[
                    {"id":24,"name":"Docs","window":600,"window_properties":{"class":"App"}}
                ]}
            ]},
            {"type":"workspace","name":"__i3_scratch","nodes":[{"id":33,"app_id":"kitty"}]}
        ]});
        let groups = from_sway(&spaces, &tree);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].windows[0].id, "@win:17");
        assert_eq!(groups[1].windows[0].id, "@win:24");
        assert_eq!(groups[1].windows[0].description, "App");
        assert!(crate::search::contains(&groups[1].windows[0], "Docs Code"));
    }
}
