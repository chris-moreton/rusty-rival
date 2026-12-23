package com.netsensia.rivalchess.measure;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.util.Log;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import java.io.File;
import java.io.FileOutputStream;
import java.nio.charset.Charset;

/**
 * One tap: Measure runs Measure.run() off the main thread, shows each line as it comes, writes
 * the results to the app's files folder and logcat (tag RIVAL_MEASURE), and Share sends them.
 * {@code adb shell am start -n com.netsensia.rivalchess.measure/.MeasureActivity --ez autorun true}
 * starts a run without a tap.
 */
public final class MeasureActivity extends Activity {
    private TextView text;
    private Button measure;
    private volatile String results = "";

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        LinearLayout layout = new LinearLayout(this);
        layout.setOrientation(LinearLayout.VERTICAL);
        measure = new Button(this);
        measure.setText("Measure");
        Button share = new Button(this);
        share.setText("Share results");
        text = new TextView(this);
        text.setTextIsSelectable(true);
        text.setText("Tap Measure three times (each run well under a minute; phones slow down when warm), then Share results"
                + " after each run. Keep the phone still and on power if you can.\n");
        ScrollView scroll = new ScrollView(this);
        scroll.addView(text);
        layout.addView(measure);
        layout.addView(share);
        layout.addView(scroll);
        setContentView(layout);

        measure.setOnClickListener(v -> start());
        share.setOnClickListener(v -> {
            Intent send = new Intent(Intent.ACTION_SEND);
            send.setType("text/plain");
            send.putExtra(Intent.EXTRA_SUBJECT, "Rival measure results");
            send.putExtra(Intent.EXTRA_TEXT, results.isEmpty() ? text.getText().toString() : results);
            startActivity(Intent.createChooser(send, "Share results"));
        });
        if (getIntent().getBooleanExtra("autorun", false)) start();
    }

    private void start() {
        measure.setEnabled(false);
        text.setText("");
        new Thread(() -> {
            try {
                results = Measure.run(line -> {
                    Log.i("RIVAL_MEASURE", line);
                    runOnUiThread(() -> text.append(line + "\n"));
                });
                // The app's external files folder (readable over USB), or its
                // private folder when there is no external storage.
                File dir = getExternalFilesDir(null);
                if (dir == null) dir = getFilesDir();
                File file = new File(dir, "rival-measure-" + System.currentTimeMillis() + ".txt");
                try (FileOutputStream f = new FileOutputStream(file)) {
                    f.write(results.getBytes(Charset.forName("UTF-8")));
                }
                Log.i("RIVAL_MEASURE", "saved " + file);
                runOnUiThread(() -> text.append("saved " + file + "\n"));
            } catch (Throwable t) {
                Log.e("RIVAL_MEASURE", "FAILED " + t, t);
                runOnUiThread(() -> text.append("FAILED " + t + "\n"));
            }
            runOnUiThread(() -> measure.setEnabled(true));
        }, "rival-measure").start();
    }
}
