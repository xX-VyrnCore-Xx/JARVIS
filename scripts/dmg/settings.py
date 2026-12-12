# dmgbuild settings for the install window (run by scripts/macos-app.sh): the app on the left, a shortcut to
# Applications on the right and an arrow between them, so dragging is obvious. Values come from `-D`.
import os

application = defines["app"]  # noqa: F821  (`defines` is provided by dmgbuild)
format = "UDZO"
files = [application]
symlinks = {"Applications": "/Applications"}
icon = defines["icon"]  # noqa: F821  (the volume's own icon)
background = defines["background"]  # noqa: F821
window_rect = ((200, 120), (600, 400))
icon_size = 128
text_size = 13
default_view = "icon-view"
show_status_bar = False
show_tab_view = False
show_toolbar = False
show_pathbar = False
show_sidebar = False
icon_locations = {os.path.basename(application): (150, 190), "Applications": (450, 190)}
