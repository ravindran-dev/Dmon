# bash completion for dmon (Dmon Desktop)
_dmon() {
  local cur prev cmds
  COMPREPLY=()
  cur="${COMP_WORDS[COMP_CWORD]}"
  prev="${COMP_WORDS[COMP_CWORD-1]}"
  cmds="init status doctor reload theme motion config wallpaper boot backup restore logs lock autolock gpu performance gaming account fetch progress profile update repair uninstall hub sdk ipc completion"
  if [[ $COMP_CWORD -eq 1 ]]; then
    COMPREPLY=($(compgen -W "$cmds --help --version" -- "$cur")); return
  fi
  case "${COMP_WORDS[1]}" in
    theme)
      if [[ $COMP_CWORD -eq 2 ]]; then COMPREPLY=($(compgen -W "list current set apply preview" -- "$cur"))
      else COMPREPLY=($(compgen -W "$(dmon theme list --json 2>/dev/null | sed -n 's/.*"id": "\(.*\)".*/\1/p') --dry-run --no-reload --json" -- "$cur")); fi ;;
    motion) COMPREPLY=($(compgen -W "full reduced off" -- "$cur")) ;;
    config)
      if [[ $COMP_CWORD -eq 2 ]]; then COMPREPLY=($(compgen -W "show path get set reset" -- "$cur"))
      else COMPREPLY=($(compgen -W "appearance.theme appearance.motion panel.logo lock.autolock" -- "$cur")); fi ;;
    autolock) COMPREPLY=($(compgen -W "status on off toggle --json" -- "$cur")) ;;
    gpu) COMPREPLY=($(compgen -W "status sleep wake" -- "$cur")) ;;
    gaming)
      if [[ $COMP_CWORD -eq 2 ]]; then COMPREPLY=($(compgen -W "run" -- "$cur"))
      else COMPREPLY=($(compgen -W "--performance --boost --hud --discrete --fps --dry-run --" -- "$cur")); fi ;;
    account) COMPREPLY=($(compgen -W "status connect sync disconnect" -- "$cur")) ;;
    wallpaper) COMPREPLY=($(compgen -W "list set pick" -- "$cur")) ;;
    boot) COMPREPLY=($(compgen -W "status install uninstall preview --static --fast --dry-run --run --json" -- "$cur")) ;;
    logs) COMPREPLY=($(compgen -W "session lock --list --lines" -- "$cur")) ;;
    restore) COMPREPLY=($(compgen -f -- "$cur")) ;;
    completion) COMPREPLY=($(compgen -W "bash zsh fish" -- "$cur")) ;;
    profile) COMPREPLY=($(compgen -W "list apply default focus battery presentation --dry-run" -- "$cur")) ;;
    update) COMPREPLY=($(compgen -W "--run" -- "$cur")) ;;
    repair) COMPREPLY=($(compgen -W "--reset-desktop" -- "$cur")) ;;
    sdk)
      if [[ $COMP_CWORD -eq 2 ]]; then COMPREPLY=($(compgen -W "init new validate build package test preview install list uninstall panel-snippet --version" -- "$cur"))
      elif [[ ${COMP_WORDS[2]} == new && $COMP_CWORD -eq 3 ]]; then COMPREPLY=($(compgen -W "widget theme service app" -- "$cur"))
      else COMPREPLY=($(compgen -f -- "$cur")); fi ;;
    ipc)
      if [[ $COMP_CWORD -eq 2 ]]; then COMPREPLY=($(compgen -W "call watch" -- "$cur"))
      else COMPREPLY=($(compgen -W "core.version core.methods theme.list theme.get theme.apply config.get sway.workspaces sway.outputs system.status notify.send task.list extensions.list theme config sway system task notify" -- "$cur")); fi ;;
    status|doctor|reload) COMPREPLY=($(compgen -W "--json" -- "$cur")) ;;
  esac
}
complete -F _dmon dmon
