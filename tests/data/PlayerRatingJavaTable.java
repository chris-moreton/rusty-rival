import com.netsensia.rivalchess.engine.rating.PlayerRating;
import com.netsensia.rivalchess.engine.rating.GameResult;
import java.util.*;

public class PlayerRatingJavaTable {
    static String hex(double d) { return Long.toHexString(Double.doubleToRawLongBits(d)); }
    public static void main(String[] a) {
        Random r = new Random(2202);
        StringBuilder sb = new StringBuilder();
        sb.append("# NET-2202 reference outputs from the Java engine's PlayerRating (rivalchess-uci master aa86c31).\n");
        sb.append("# update\\tplayer bits\\topponent\\tresult\\tgames already rated\\tnew rating bits\n");
        sb.append("# opponent\\tplayer bits\\toffset\\topponent elo\n");
        List<Double> players = new ArrayList<>();
        for (int p = 0; p <= 3200; p += 37) players.add((double) p);
        for (double p : new double[]{600, 400, 2800, 1000, 1200.5, 599.5, 600.5, -0.5, 399.5, 2799.5, 2800.5, 1e9, -1e9, 0.49999999999999994, 1000.4999999999999})
            players.add(p);
        for (int i = 0; i < 300; i++) players.add(200 + r.nextDouble() * 2800);
        // A walk of real rating histories: each step feeds the last output back in.
        double walk = PlayerRating.START;
        GameResult[] results = GameResult.values();
        int[] gamesList = {0, 1, 19, 20, 21, 100};
        int updates = 0;
        for (double p : players) {
            for (int k = 0; k < 4; k++) {
                int opp = 400 + r.nextInt(2401);
                GameResult res = results[r.nextInt(3)];
                int g = gamesList[r.nextInt(gamesList.length)];
                sb.append("update\t").append(hex(p)).append('\t').append(opp).append('\t').append(res).append('\t').append(g).append('\t')
                  .append(hex(PlayerRating.update(p, opp, res, g))).append('\n');
                updates++;
            }
        }
        for (int g = 0; g < 600; g++) {
            int opp = PlayerRating.opponentElo(walk, r.nextInt(401) - 200);
            GameResult res = results[r.nextInt(3)];
            double next = PlayerRating.update(walk, opp, res, g);
            sb.append("update\t").append(hex(walk)).append('\t').append(opp).append('\t').append(res).append('\t').append(g).append('\t').append(hex(next)).append('\n');
            walk = next;
            players.add(walk);
        }
        int[] offsets = {0, 1, -1, 50, -50, 150, -150, 200, -200, 400, -400, 3000, -3000};
        for (double p : players) {
            for (int k = 0; k < 2; k++) {
                int off = offsets[r.nextInt(offsets.length)];
                sb.append("opponent\t").append(hex(p)).append('\t').append(off).append('\t').append(PlayerRating.opponentElo(p, off)).append('\n');
            }
        }
        System.out.print(sb);
    }
}
