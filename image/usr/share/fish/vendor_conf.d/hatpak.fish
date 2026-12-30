# What `hatpak install` put there, for you and for everyone. It comes last, so none of it can take
# the place of a program that came with the system.
for place in ~/.local/hatpak/bin /var/lib/hatpak/bin
    if not contains $place $PATH
        set -gx PATH $PATH $place
    end
end
