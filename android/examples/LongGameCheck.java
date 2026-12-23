// A 600-ply line through the JNI bindings, run by check-host.sh under -Xcheck:jni,
// which reports any native call that holds too many local references (NET-2204
// review: before Android 8 a native call may hold only 512).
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
