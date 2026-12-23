# Java cross-check (NET-2199)

`mobile/tests/crosscheck.rs` compares `RivalEngine::inspect_position` with the Java engine's `inspectPosition`,
using `mobile/tests/data/java_inspect.txt`: the Java facade's answers (FEN, state, sorted legal moves, or `ERROR`)
for the lines `examples/crosscheck.rs gen 2199 120` writes. To regenerate it, or to check a larger set:

```sh
# The Java jar: a clone of rivalchess-uci at v41.0.0 (master a0c2360), built with JDK 17.
git clone <rivalchess-uci> java-build && cd java-build && git checkout a0c2360
JAVA_HOME=<jdk17> ./gradlew jar -x test          # build/libs/rivalchess-41.0.0.jar

# Lines, the Java answers, and this engine's answers.
cargo run --release -p rusty-rival-mobile --example crosscheck gen 2199 120 > lines.txt
javac -cp rivalchess-41.0.0.jar -d out mobile/tools/java-crosscheck/CrossCheck.java
java -cp rivalchess-41.0.0.jar:out CrossCheck < lines.txt > mobile/tests/data/java_inspect.txt
cargo run --release -p rusty-rival-mobile --example crosscheck run < lines.txt | diff mobile/tests/data/java_inspect.txt -
```

On 23 Dec 2026 `gen 77 3000` (26,980 lines) differed in one line only, the accepted difference listed in the test:
an orthodox castle written king-takes-rook (`e1h1` with chess960 off), which this engine accepts and Java rejects.
