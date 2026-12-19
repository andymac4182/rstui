# Run cargo build --release -p rstui --example inbox from the checkout first.
# Keep the demo independent of the user's saved state, including on replay.
Output docs/media/inbox.gif
Output target/vhs/inbox.txt
Source vhs/common.tape
Set Width 1920
Set Height 960
Set FontFamily "Menlo"
Set FontSize 14
Set Framerate 10
Set TypingSpeed 65ms

Hide
Type 'mkdir -p target/vhs && d=$(mktemp -d target/vhs/inbox.XXXXXX) && FORCE_COLOR=3 target/release/examples/inbox --state "${d:?}/demo.json"'
Enter
Sleep 1s
Show
Sleep 900ms
Type "g"
Sleep 550ms
Type "team-8921"
Sleep 750ms
Enter
Sleep 500ms
Type " "
Sleep 500ms
Type "n"
Sleep 500ms
Type "Review the rollout with Mia"
Sleep 550ms
Enter
Sleep 1250ms
Type "i"
Sleep 1450ms
Escape
Sleep 500ms
Hide
Type "q"
Sleep 400ms
Type 'FORCE_COLOR=3 target/release/examples/inbox --state "${d:?}/demo.json"'
Enter
Sleep 850ms
Show
Sleep 1600ms
Hide
Type "q"
Sleep 350ms
