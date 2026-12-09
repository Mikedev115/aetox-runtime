// The flat constants table: how many names, that the names are Node's, and the
// values of the ones a package actually compares against.
import constants from "node:constants";

const say = (k, v) => console.log(k + "=" + JSON.stringify(v));

say("count", Object.keys(constants).length);
say("F_OK", constants.F_OK);
say("R_OK", constants.R_OK);
say("W_OK", constants.W_OK);
say("X_OK", constants.X_OK);
say("O_RDONLY", constants.O_RDONLY);
say("O_WRONLY", constants.O_WRONLY);
say("O_RDWR", constants.O_RDWR);
say("O_CREAT", constants.O_CREAT);
say("O_TRUNC", constants.O_TRUNC);
say("O_APPEND", constants.O_APPEND);
say("COPYFILE_EXCL", constants.COPYFILE_EXCL);
say("S_IFMT", constants.S_IFMT);
say("S_IFREG", constants.S_IFREG);
say("S_IFDIR", constants.S_IFDIR);
say("EACCES", constants.EACCES);
say("ENOENT", constants.ENOENT);
say("EPERM", constants.EPERM);
say("WSAEACCES", constants.WSAEACCES);
say("PRIORITY_NORMAL", constants.PRIORITY_NORMAL);
say("SIGINT", constants.SIGINT);
say("SIGTERM", constants.SIGTERM);
say("UV_FS_COPYFILE_EXCL", constants.UV_FS_COPYFILE_EXCL);
say("SSL_OP_NO_TLSv1_3", constants.SSL_OP_NO_TLSv1_3);
say("RSA_PKCS1_PADDING", constants.RSA_PKCS1_PADDING);
// The table has to be the same set of names as Node's, not a superset with
// invented entries: the sorted list is what the surface check reads.
say("sorted", Object.keys(constants).sort().join(",").length);
say("all numbers or strings", Object.keys(constants).every((k) => {
  const t = typeof constants[k];
  return t === "number" || t === "string";
}));
