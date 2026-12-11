/*
 * shim.c - a GnuCOBOL-callable module whose body is a Java program.
 *
 * Built as <PROG>.<module ext> and dropped into the EOD's library directory in place of the COBOL
 * module, so `CALL 'PROG' USING parms` from unchanged COBOL callers lands here. On the first call
 * the shim starts a JVM in the calling process (one JVM per batch step, i.e. per COBOL run unit)
 * and every call is forwarded to LegibleBridge.call(byte[]), which runs the Java candidate on a
 * copy of the caller's parameter block; the bytes are copied back and the candidate's RETURN-CODE
 * is returned. CALLs the Java makes (HostEnv.call) come back through NativeHostEnv.nativeCall and
 * go to the real COBOL callee via cob_call.
 *
 * Compile-time: -DPROG=PAYLIMIT -DLINKLEN=129 -DLINKNAME='"PAY-LIMIT-PARMS"' -DCLASSPATH='"..."'
 */
#include <jni.h>
#include <libcob.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#if !defined(PROG) || !defined(LINKLEN) || !defined(LINKNAME) || !defined(CLASSPATH)
#error "define PROG, LINKLEN, LINKNAME and CLASSPATH"
#endif

#define STR2(x) #x
#define STR(x) STR2(x)

static JavaVM *jvm;
static jclass bridge;
static jmethodID bridge_call;

static void die(JNIEnv *env, const char *what) {
  fprintf(stderr, "legible-shim(%s): %s\n", STR(PROG), what);
  if (env && (*env)->ExceptionCheck(env)) (*env)->ExceptionDescribe(env);
  fflush(stderr);
  exit(97);
}

/* NativeHostEnv.nativeCall(String target, byte[][] args): CALL target USING args (by reference). */
static void JNICALL native_call(JNIEnv *env, jclass cls, jstring target, jobjectArray args) {
  (void) cls;
  const char *name = (*env)->GetStringUTFChars(env, target, NULL);
  int argc = args ? (*env)->GetArrayLength(env, args) : 0;
  void *argv[32];
  jbyteArray arrays[32];
  jsize lens[32];
  if (argc > 32) die(env, "more than 32 CALL arguments");
  for (int i = 0; i < argc; i++) {
    arrays[i] = (jbyteArray) (*env)->GetObjectArrayElement(env, args, i);
    lens[i] = (*env)->GetArrayLength(env, arrays[i]);
    argv[i] = malloc(lens[i] > 0 ? lens[i] : 1);
    (*env)->GetByteArrayRegion(env, arrays[i], 0, lens[i], (jbyte *) argv[i]);
  }
  cob_call(name, argc, argv);
  for (int i = 0; i < argc; i++) {
    (*env)->SetByteArrayRegion(env, arrays[i], 0, lens[i], (jbyte *) argv[i]);
    free(argv[i]);
    (*env)->DeleteLocalRef(env, arrays[i]);
  }
  (*env)->ReleaseStringUTFChars(env, target, name);
}

static JNIEnv *start_jvm(void) {
  JNIEnv *env;
  const char *cp = getenv("LEGIBLE_BRIDGE_CP");
  char cp_option[4096];
  char linkage_option[256];
  snprintf(cp_option, sizeof cp_option, "-Djava.class.path=%s", cp ? cp : CLASSPATH);
  snprintf(linkage_option, sizeof linkage_option, "-Dlegible.linkage=%s", LINKNAME);
  JavaVMOption options[] = {
    {.optionString = cp_option},
    {.optionString = linkage_option},
    {.optionString = "-XX:-UsePerfData"},
    {.optionString = "-Xss16m"},
  };
  JavaVMInitArgs init = {
    .version = JNI_VERSION_1_8,
    .nOptions = sizeof options / sizeof options[0],
    .options = options,
    .ignoreUnrecognized = JNI_FALSE,
  };
  if (JNI_CreateJavaVM(&jvm, (void **) &env, &init) != JNI_OK) die(NULL, "JNI_CreateJavaVM failed");
  jclass host = (*env)->FindClass(env, "NativeHostEnv");
  if (!host) die(env, "class NativeHostEnv not found");
  JNINativeMethod methods[] = {
    {"nativeCall", "(Ljava/lang/String;[[B)V", (void *) native_call},
  };
  if ((*env)->RegisterNatives(env, host, methods, 1) != 0) die(env, "RegisterNatives failed");
  jclass local = (*env)->FindClass(env, "LegibleBridge");
  if (!local) die(env, "class LegibleBridge not found");
  bridge = (jclass) (*env)->NewGlobalRef(env, local);
  bridge_call = (*env)->GetStaticMethodID(env, bridge, "call", "([B)I");
  if (!bridge_call) die(env, "LegibleBridge.call(byte[]) not found");
  return env;
}

int PROG(unsigned char *parms) {
  JNIEnv *env;
  if (!jvm) env = start_jvm();
  else if ((*jvm)->GetEnv(jvm, (void **) &env, JNI_VERSION_1_8) != JNI_OK) die(NULL, "GetEnv failed");
  jbyteArray block = (*env)->NewByteArray(env, LINKLEN);
  (*env)->SetByteArrayRegion(env, block, 0, LINKLEN, (const jbyte *) parms);
  jint rc = (*env)->CallStaticIntMethod(env, bridge, bridge_call, block);
  if ((*env)->ExceptionCheck(env)) die(env, "Java candidate threw");
  (*env)->GetByteArrayRegion(env, block, 0, LINKLEN, (jbyte *) parms);
  (*env)->DeleteLocalRef(env, block);
  return rc;
}
