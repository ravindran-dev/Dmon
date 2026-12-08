# bash completion for dmon (Dmon Desktop)
_dmon() {
  local cur prev cmds
  COMPREPLY=()
  cur="${COMP_WORDS[COMP_CWORD]}"
  prev="${COMP_WORDS[COMP_CWORD-1]}"
  cmds="init status doctor reload theme motion config wallpaper boot backup restore logs lock autolock gpu account fetch completion"
  if [[ $COMP_CWORD -eq 1 ]]; then
    COMPREPLY=($(compgen -W "$cmds --help --version" -- "$cur")); return
  fi
  case "${COMP_WORDS[1]}" in
    theme)
      if [[ $COMP_CWORD -eq 2 ]]; then COMPREPLY=($(compgen -W "list current set preview" -- "$cur"))
      else COMPREPLY=($(compgen -W "$(dmon theme list --json 2>/dev/null | sed -n 's/.*"id": "\(.*\)".*/\1/p') --dry-run --no-reload --json" -- "$cur")); fi ;;
    motion) COMPREPLY=($(compgen -W "full reduced off" -- "$cur")) ;;
    config)
      if [[ $COMP_CWORD -eq 2 ]]; then COMPREPLY=($(compgen -W "show path get set reset" -- "$cur"))
      else COMPREPLY=($(compgen -W "appearance.theme appearance.motion panel.logo lock.autolock" -- "$cur")); fi ;;
    autolock) COMPREPLY=($(compgen -W "status on off toggle --json" -- "$cur")) ;;
    gpu) COMPREPLY=($(compgen -W "status sleep wake" -- "$cur")) ;;
    account) COMPREPLY=($(compgen -W "status connect sync disconnect" -- "$cur")) ;;
    wallpaper) COMPREPLY=($(compgen -W "list set pick" -- "$cur")) ;;
    boot) COMPREPLY=($(compgen -W "status install uninstall preview --static --fast --dry-run --run --json" -- "$cur")) ;;
    logs) COMPREPLY=($(compgen -W "session lock --list --lines" -- "$cur")) ;;
    restore) COMPREPLY=($(compgen -f -- "$cur")) ;;
    completion) COMPREPLY=($(compgen -W "bash zsh fish" -- "$cur")) ;;
    status|doctor|reload) COMPREPLY=($(compgen -W "--json" -- "$cur")) ;;
  esac
}
complete -F _dmon dmon
