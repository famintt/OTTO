package android.app;
import android.content.Intent;
public class Activity {
  public static final int RESULT_OK = -1;
  public static final int RESULT_CANCELED = 0;
  public boolean finishing, destroyed, failStart;
  public int startedRequests;
  public Runnable onStartConsent;
  public boolean isFinishing() { return finishing; }
  public boolean isDestroyed() { return destroyed; }
  public void startActivityForResult(Intent intent, int requestCode) {
    if (failStart) throw new IllegalStateException("consent dialog failed");
    startedRequests++;
    if (onStartConsent != null) onStartConsent.run();
  }
}
