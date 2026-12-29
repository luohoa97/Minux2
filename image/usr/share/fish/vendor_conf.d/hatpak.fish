# What `hatpak install` put there. It comes last, so none of it can take the place of a
# program that came with the system.
if not contains ~/.local/hatpak/bin $PATH
    set -gx PATH $PATH ~/.local/hatpak/bin
end
