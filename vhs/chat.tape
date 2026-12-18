# Run cargo build --release -p rstui-kitchen-sink --example chat first.
Output target/vhs/chat.gif
Source vhs/common.tape
Set Width 2056
Set Height 1290
Set FontFamily "Menlo"
Set FontSize 12
Set Framerate 12
Set TypingSpeed 85ms

Hide
Type "FORCE_COLOR=3 target/release/examples/chat"
Enter
Sleep 1s
Show
Sleep 600ms
Type "p"
Sleep 400ms
Type "/team-9999"
Sleep 600ms
Enter
Sleep 650ms
Type " "
Enter
Type "Hello from channel 9999!"
Enter
Sleep 1400ms
Hide
Type "q"
