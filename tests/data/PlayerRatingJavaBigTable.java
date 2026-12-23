import com.netsensia.rivalchess.engine.rating.PlayerRating;
import com.netsensia.rivalchess.engine.rating.GameResult;
import java.util.*;
import java.io.*;

public class PlayerRatingJavaBigTable {
    static String hex(double d) { return Long.toHexString(Double.doubleToRawLongBits(d)); }
    public static void main(String[] a) throws Exception {
        long seed = Long.parseLong(a[0]); int n = Integer.parseInt(a[1]);
        Random r = new Random(seed);
        GameResult[] results = GameResult.values();
        PrintWriter out = new PrintWriter(new BufferedWriter(new OutputStreamWriter(System.out), 1<<20));
        for (int i = 0; i < n; i++) {
            double p;
            switch (i % 4) {
                case 0: p = 200 + r.nextDouble() * 2800; break;
                case 1: p = -5000 + r.nextDouble() * 15000; break;
                case 2: p = Math.floor(r.nextDouble()*3000) + (r.nextInt(3)-1) * Math.ulp(1000.0) + 0.5; break;
                default: p = Double.longBitsToDouble(0x4000000000000000L + (r.nextLong() & 0x00FFFFFFFFFFFFFFL)); break;
            }
            if (!Double.isFinite(p)) p = 600;
            int opp = (i % 7 == 0) ? r.nextInt() / 1000 : 400 + r.nextInt(2401);
            GameResult res = results[r.nextInt(3)];
            int g = r.nextInt(40);
            out.print(hex(p)); out.print('\t'); out.print(opp); out.print('\t'); out.print(res); out.print('\t'); out.print(g); out.print('\t'); out.println(hex(PlayerRating.update(p, opp, res, g)));
        }
        // realistic walks
        for (int w = 0; w < n / 500; w++) {
            double walk = 600;
            for (int g = 0; g < 500; g++) {
                int opp = PlayerRating.opponentElo(walk, r.nextInt(401) - 200);
                GameResult res = results[r.nextInt(3)];
                double next = PlayerRating.update(walk, opp, res, g);
                out.print(hex(walk)); out.print('\t'); out.print(opp); out.print('\t'); out.print(res); out.print('\t'); out.print(g); out.print('\t'); out.println(hex(next));
                walk = next;
            }
        }
        out.flush();
    }
}
