package com.netsensia.rivalchess.r8check;

import android.app.Activity;
import android.os.Bundle;
import android.util.Log;

/** Runs EngineSmoke off the main thread and logs RIVAL_R8_CHECK ok / FAILED for run-check.sh. */
public final class CheckActivity extends Activity {
    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        // run-check.sh passes a fresh token per run, so it never reads an older run's lines.
        final String run = String.valueOf(getIntent().getStringExtra("run"));
        new Thread(new Runnable() {
            @Override
            public void run() {
                try {
                    String summary = EngineSmoke.run();
                    Log.i("RIVAL_R8_CHECK", run + " " + summary.replace("\n", " | "));
                    Log.i("RIVAL_R8_CHECK", run + " RESULT ok");
                } catch (Throwable t) {
                    Log.e("RIVAL_R8_CHECK", run + " RESULT FAILED " + t, t);
                }
            }
        }, "r8-check").start();
    }
}
