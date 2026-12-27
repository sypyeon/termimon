D="$HOME/Library/Application Support/termimon"; mkdir -p "$D"; cp check/partner.json "$D/"; echo '{"place":"Desktop","size":"Large","visible":true,"automatic":false}' > "$D/settings.json"
P=$PWD/target/release/termimon
shot(){ screencapture -x s.png; sips -Z 1100 -s format jpeg -s formatOptions 60 s.png --out s.jpg >/dev/null; base64 -i s.jpg | tr -d '\n' | fold -w 3000 | sed "s/^/IMG-mac-$1 /"; echo; }
$P; echo "start $?"; sleep 3; ./m list; shot 1
./m try left; ./m list; shot 2; sleep 5
./m try right; ./m move menu 0.5 0.3; sleep .5; ./m list; shot 3
./m click menu 0.5 0.3; sleep 8; ./m list; shot 4; pgrep -fl termimon; cat ~/Library/Caches/termimon/open.command
./m try right; ./m click menu 0.5 0.9; sleep 1; pgrep -fl desktop-pet; echo "left: $?"
