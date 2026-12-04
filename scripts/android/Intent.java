package android.content;
public class Intent {
  public static final int FLAG_ACTIVITY_NEW_TASK=0x10000000;
  private long generation;
  public Intent() {} public Intent(Context c, Class<?> cls) {}
  public Intent putExtra(String k,long v) { generation=v; return this; }
  public long getLongExtra(String k,long d) { return generation; }
  public Intent addFlags(int f) { return this; }
}
