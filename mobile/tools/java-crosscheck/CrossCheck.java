// Runs app-API lines through the Java engine's RivalEngine.inspectPosition and
// prints what it says, in the format mobile/examples/crosscheck.rs prints, so
// the two can be compared (NET-2199). Reads lines from stdin:
//
//     <fen>|<0 or 1 for chess960>|<moves separated by spaces>
//
// and writes for each:
//
//     <the same input>|<fen>|<state>|<legal moves, sorted, space separated>
//     <the same input>|ERROR
//
// Build and run against a rivalchess-uci jar (v41.0.0, master a0c2360):
//     javac -cp rival.jar -d out CrossCheck.java
//     java -cp rival.jar:out CrossCheck < lines.txt
import com.netsensia.rivalchess.api.RivalEngine;
import java.io.BufferedReader;
import java.io.InputStreamReader;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;

public class CrossCheck {
    public static void main(String[] args) throws Exception {
        RivalEngine engine = new RivalEngine();
        BufferedReader in = new BufferedReader(new InputStreamReader(System.in));
        StringBuilder out = new StringBuilder();
        String line;
        while ((line = in.readLine()) != null) {
            if (line.isEmpty()) continue;
            String[] f = line.split("\\|", -1);
            List<String> moves = f[2].isEmpty() ? Collections.emptyList() : Arrays.asList(f[2].split(" "));
            out.append(line).append('|');
            try {
                RivalEngine.Position p = engine.inspectPosition(f[0], moves, f[1].equals("1"));
                List<String> legal = new ArrayList<>(p.getLegalMoves());
                Collections.sort(legal);
                out.append(p.getFen()).append('|').append(p.getState()).append('|').append(String.join(" ", legal));
            } catch (IllegalArgumentException e) {
                out.append("ERROR");
            }
            out.append('\n');
        }
        System.out.print(out);
    }
}
