// Reference code: a 600-ply game, one search per move, as a long game in the app runs. Copy it into a
// test or debug screen of the app to check long games on a device (off the main thread). The engine is
// an Android native library, so this does not run on a desktop JVM against the AAR.
import com.netsensia.rivalchess.api.RivalEngine;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

public final class LongGameCheck {
    public static void main(String[] args) throws Exception {
        List<String> line = new ArrayList<>();
        for (int i = 0; i < 150; i++) line.addAll(Arrays.asList("g1f3", "g8f6", "f3g1", "f6g8"));
        try (RivalEngine engine = new RivalEngine()) {
            RivalEngine.Position p = engine.inspectPosition(RivalEngine.START_FEN, line, false);
            if (p.getState() != RivalEngine.State.FIFTY_MOVE || !p.getFen().endsWith(" 600 301")) throw new AssertionError(p.getFen() + " " + p.getState());
            RivalEngine.Result r = engine.startSearch(RivalEngine.START_FEN, line, false, 50).await();
            if (r.getStatus() != RivalEngine.Status.MOVE) throw new AssertionError(r);
            System.out.println("600 plies: " + p.getFen() + ", reply " + r.getMove());
        }
    }
}
