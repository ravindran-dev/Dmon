# fish completion for dmon (Dmon Desktop)
set -l cmds init status doctor reload theme motion config wallpaper boot backup restore logs lock autolock gpu account fetch completion
complete -c dmon -f
complete -c dmon -n "not __fish_seen_subcommand_from $cmds" -a "$cmds"
complete -c dmon -n "__fish_seen_subcommand_from theme" -a "list current set preview (dmon theme list --json 2>/dev/null | string match -r '\"id\": \"(\\w+)\"' | string match -rv id)"
complete -c dmon -n "__fish_seen_subcommand_from motion" -a "full reduced off"
complete -c dmon -n "__fish_seen_subcommand_from config" -a "show path get set reset appearance.theme appearance.motion panel.logo lock.autolock"
complete -c dmon -n "__fish_seen_subcommand_from autolock" -a "status on off toggle"
complete -c dmon -n "__fish_seen_subcommand_from wallpaper" -a "list set pick"
complete -c dmon -n "__fish_seen_subcommand_from boot" -a "status install uninstall preview" -l static -l fast -l dry-run -l run
complete -c dmon -n "__fish_seen_subcommand_from logs" -a "session lock"
complete -c dmon -n "__fish_seen_subcommand_from completion" -a "bash zsh fish"
complete -c dmon -n "__fish_seen_subcommand_from gpu" -a "status sleep wake"
complete -c dmon -n "__fish_seen_subcommand_from account" -a "status connect sync disconnect"
