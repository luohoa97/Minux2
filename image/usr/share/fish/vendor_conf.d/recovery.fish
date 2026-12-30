# Whoever typed the recovery key to log in may not know the password any more.
if status is-interactive; and set -q USED_RECOVERY
    echo "You logged in with the recovery key. To choose a new password, run 'user password', and type the recovery key as the old one."
end
