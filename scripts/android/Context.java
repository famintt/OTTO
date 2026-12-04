package android.content;
import java.util.concurrent.LinkedBlockingQueue;
public class Context {
  public final LinkedBlockingQueue<Intent> starts = new LinkedBlockingQueue<>();
  public int stops, activities; public boolean failStart, failActivity;
  public Object startForegroundService(Intent i) { if(failStart) throw new IllegalStateException("start failed"); starts.add(i); return this; }
  public boolean stopService(Intent i) { stops++; return true; }
  public void startActivity(Intent i) { if(failActivity) throw new IllegalStateException("activity failed"); activities++; }
}
