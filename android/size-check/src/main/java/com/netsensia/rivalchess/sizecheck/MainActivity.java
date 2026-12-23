package com.netsensia.rivalchess.sizecheck;

import android.app.Activity;
import android.os.Bundle;
import android.util.Log;

/** The whole app: calls Probe, which uses the engine in the withEngine flavor only. */
public final class MainActivity extends Activity {
    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        new Thread(new Runnable() {
            @Override
            public void run() {
                Log.i("RIVAL_SIZE_CHECK", Probe.run());
            }
        }).start();
    }
}
